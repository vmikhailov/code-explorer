//! Architectural viewpoints (`c1`, `c2`, `c3`, `clusters`, `tiers`, `domain-map`,
//! `bounded-contexts`, `database-map`, `data-flow`, `project-map`) and Mermaid / C4
//! diagram exporter (`DiagramExporter.cs` + `ArchitectureViewEngine.cs`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use ce_ontology::{ArchitectureViewKind, DiagramFormat, DiagramType};
use serde::Serialize;
use serde_json::Value;

use crate::clusters::{ClusterBoundaryEdgeDto, WorkspaceClusterDto};
use crate::error::Result;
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
    shared_libraries: Option<WorkspaceClusterDto>,
    context_links: Vec<ClusterBoundaryEdgeDto>,
    cqrs_messages: Vec<CqrsMessageItemDto>,
}

#[derive(Serialize)]
struct DbMappingDto {
    workload: String,
    target: String,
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
            ArchitectureViewKind::Component | ArchitectureViewKind::ProjectMap => {
                self.build_component_or_project_map_view(view, project_filter)
            }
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
            DiagramType::BoundedContexts | DiagramType::DomainServices => {
                self.export_clusters_mermaid(include_libraries)
            }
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
            shared_libraries: clusters.shared_libraries,
            context_links: clusters.boundary_edges,
            cqrs_messages,
        };
        Ok(serde_json::to_value(dto)?)
    }

    fn build_database_map_view(&self) -> Result<Value> {
        let q = "MATCH (w)-[:USES_DB|OWNS]->(d) WHERE (d:Database OR d:Table) \
                 RETURN w.name, labels(w), d.name, labels(d), d.sensitivity LIMIT 500";
        let rows = self
            .store
            .execute_cypher(q, &BTreeMap::new())
            .map(|r| r.rows)
            .unwrap_or_default();
        let mut by_target: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut mappings = Vec::new();
        for row in rows {
            let workload = row_str(&row, 0);
            let target = row_str(&row, 2);
            let sens = row_str(&row, 4);
            if !workload.is_empty() && !target.is_empty() {
                by_target
                    .entry(target.to_owned())
                    .or_default()
                    .insert(workload.to_owned());
                mappings.push(DbMappingDto {
                    workload: workload.to_owned(),
                    target: target.to_owned(),
                    sensitivity: sens.to_owned(),
                });
            }
        }
        let shared_databases_and_tables: Vec<SharedDbTargetDto> = by_target
            .into_iter()
            .filter(|(_, owners)| owners.len() > 1)
            .map(|(target, shared_by)| SharedDbTargetDto { target, shared_by })
            .collect();
        let dto = DatabaseMapViewDto {
            view: ArchitectureViewKind::DatabaseMap.as_str(),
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
        let projs: Vec<&ProjectArchitectureEntry> = base
            .projects
            .iter()
            .filter(|p| include_libraries || !is_library_layer_or_path(p))
            .collect();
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
        let projs: Vec<&ProjectArchitectureEntry> = base
            .projects
            .iter()
            .filter(|p| include_libraries || !is_library_layer_or_path(p))
            .collect();
        let mut sb = String::from("C4Container\n");
        let _ = writeln!(sb, "  title Container Diagram for {}", base.workspace);
        let mut known_ids = BTreeSet::new();
        append_c4_containers(&mut sb, &mut known_ids, &projs, &base);
        append_c4_rels(&mut sb, &known_ids, &projs);
        Ok(sb)
    }

    fn export_lineage_mermaid(&self, filter: Option<&str>) -> Result<String> {
        let report = self.inspect_data_lineage(filter.unwrap_or("*"))?;
        let mut sb = String::from("flowchart LR\n");
        for tbl in &report.tables {
            let tid = prefixed_id("tbl_", &tbl.table_name);
            let _ = writeln!(sb, "  {tid}[(\"{}\")]", tbl.table_name);
            for w in tbl.writers.iter().take(15) {
                let wid = prefixed_id("fn_", w);
                let _ = writeln!(sb, "  {wid}[\"{w}\"] -->|WRITES_TO| {tid}");
            }
            for r in tbl.readers.iter().take(15) {
                let rid = prefixed_id("fn_", r);
                let _ = writeln!(sb, "  {tid} -->|READ_BY| {rid}[\"{r}\"]");
            }
        }
        Ok(sb)
    }

    fn export_er_mermaid(&self) -> Result<String> {
        let mut sb = String::from("erDiagram\n");
        let fk_res = self.store.execute_cypher(
            "MATCH (a:Table)-[r:REFERENCES]->(b:Table) RETURN a.name, b.name, coalesce(r.operation, 'fk') LIMIT 300",
            &BTreeMap::new(),
        )?;
        for row in &fk_res.rows {
            let a = sanitize_id(row_str_or(row, 0, "T1"));
            let b = sanitize_id(row_str_or(row, 1, "T2"));
            let op = row_str_or(row, 2, "fk");
            let _ = writeln!(sb, "  {b} ||--o{{ {a} : \"{op}\"");
        }
        Ok(sb)
    }

    fn export_cqrs_mermaid(&self) -> Result<String> {
        let mut sb = String::from("flowchart LR\n");
        let res = self.store.execute_cypher(
            "MATCH (fn:Function)-[r:HANDLES_COMMAND|HANDLES_QUERY|HANDLES_EVENT]->(m:Message) \
             RETURN m.name, type(r), fn.name LIMIT 200",
            &BTreeMap::new(),
        )?;
        for row in &res.rows {
            let msg = row_str_or(row, 0, "Msg");
            let rel = row_str_or(row, 1, "HANDLES");
            let handler = row_str_or(row, 2, "Handler");
            let mid = prefixed_id("msg_", msg);
            let hid = prefixed_id("fn_", handler);
            let _ = writeln!(sb, "  {mid}{{\"{msg}\"}} -->|{rel}| {hid}[\"{handler}\"]");
        }
        Ok(sb)
    }

    fn export_clusters_mermaid(&self, include_libraries: bool) -> Result<String> {
        let report = self.partition_workspace_clusters(None, 1.0, 0.15, None)?;
        let mut sb = String::from("flowchart TD\n");
        for c in &report.clusters {
            append_cluster_mermaid_node(&mut sb, c);
        }
        if include_libraries
            && let Some(ref sl) = report.shared_libraries
        {
            append_cluster_mermaid_node(&mut sb, sl);
        }
        append_cluster_mermaid_edges(&mut sb, &report.boundary_edges, include_libraries);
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
    if let Some(sc) = scope.map(str::trim).filter(|s| !s.is_empty()) {
        let esc = sc.replace('\'', "''").to_ascii_lowercase();
        let _ = write!(
            cypher,
            "AND (toLower(coalesce(t.project_name, '')) CONTAINS '{esc}' OR toLower(coalesce(t.file_path, '')) CONTAINS '{esc}') "
        );
    }
    cypher.push_str(
        "RETURN t.name AS name, coalesce(t.project_name, '') AS project, coalesce(t.file_path, '') AS file LIMIT 300",
    );
    cypher
}

fn append_mermaid_nodes(
    sb: &mut String,
    known_ids: &mut BTreeSet<String>,
    projs: &[&ProjectArchitectureEntry],
    base: &ArchitectureMapReport,
) {
    if !projs.is_empty() {
        sb.push_str("  subgraph Projects [\"Applications & Services\"]\n");
        for p in projs {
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
        let _ = writeln!(
            sb,
            "  Container({id}, \"{}\", \"{}\", \"{}\")",
            p.name, p.language, p.layer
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
    include_libraries: bool,
) {
    const SHARED_ID: &str = "shared-libraries";
    for edge in edges {
        if !include_libraries && (edge.from_cluster == SHARED_ID || edge.to_cluster == SHARED_ID) {
            continue;
        }
        let from = prefixed_id("cl_", &edge.from_cluster);
        let to = prefixed_id("cl_", &edge.to_cluster);
        let _ = writeln!(sb, "  {from} -->|{} edges| {to}", edge.edge_count);
    }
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
    p.layer == ce_ontology::ProjectLayer::CoreDomain.label()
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
