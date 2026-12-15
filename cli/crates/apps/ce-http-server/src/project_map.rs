//! Exact port of C# `ArchitectureViewEngine.ProjectMap.cs` and `CodeExplorer.Analysis.ProjectMap`
//! (`ProjectMapBuilder`, `ProjectMapBuilder.ClassMap`, `ProjectMapPartitioner`, `ProjectMapClassifier`,
//! `ProjectMapGraphMapper`) for 1-to-1 `14_view_projectmap_bff` WebSocket & REST parity.

use crate::routes::ServerContext;
use crate::topology::{TopoEdge, TopoGraph, TopoNode};
use ce_ontology::{
    NodeKind, RelationshipKind, decode_node_kind, decode_rel_kind, node_kinds_in_sql,
    rel_kinds_in_sql,
};
use ce_storage::GraphStore;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

const MAX_SAMPLES_PER_EDGE: usize = 8;
const MAX_RESOURCES: usize = 40;
const MAX_CLASSES: usize = 80;
const MAX_ENTRY_POINT_NODES: usize = 64;
const MAX_LISTED_FILES: usize = 25;
const EDGE_ROW_LIMIT: usize = 200_000;

// Exact `.NET` `JsonSerializer.Serialize` output for `TierDefinitions` (note `\u0026` for `&` and `\u002B` for `+`).
const PROJECT_MAP_TIERS_DOTNET_JSON: &str = r#"[{"tier":0,"label":"EntryPoints \u0026 Endpoints","description":"CLI commands, HTTP/gRPC/MCP endpoints, and external triggers (Orbit 0)"},{"tier":1,"label":"Classes \u2014 Orbit 1","description":"Entry handlers and direct orchestrators (BFS Depth 1)"},{"tier":2,"label":"Classes \u2014 Orbit 2","description":"Application and domain services (BFS Depth 2)"},{"tier":3,"label":"Classes \u2014 Orbit 3","description":"Engine, repositories, and lower-level services (BFS Depth 3)"},{"tier":4,"label":"Classes \u2014 Orbit 4\u002B","description":"Foundation classes, helpers, and deep dependencies (BFS Depth 4\u002B)"},{"tier":5,"label":"Transports, Buses \u0026 Libraries","description":"Message buses, topics, external services, and workspace libraries (Orbit 5)"},{"tier":6,"label":"Databases \u0026 Storage","description":"Databases, tables, procedures, and datasets (Orbit 6)"}]"#;

const LIFTED_REL_KINDS: &[RelationshipKind] = &[
    RelationshipKind::Calls,
    RelationshipKind::UsesType,
    RelationshipKind::Implements,
    RelationshipKind::InheritsFrom,
    RelationshipKind::Triggers,
    RelationshipKind::Instantiates,
];

const RESOURCE_NODE_KINDS: &[NodeKind] = &[
    NodeKind::Table,
    NodeKind::Topic,
    NodeKind::ExternalService,
    NodeKind::Database,
    NodeKind::CloudService,
    NodeKind::DataSet,
    NodeKind::Procedure,
];

const DATA_RESOURCE_KINDS: &[&str] = &["Table", "Database", "Query", "DataSet", "Procedure"];

const NON_CODE_EXTENSIONS: &[&str] = &[
    ".json", ".xml", ".yaml", ".yml", ".md", ".txt", ".css", ".scss", ".less", ".html", ".htm",
    ".svg", ".png", ".jpg", ".jpeg", ".gif", ".ico", ". lock", ".config", ".csproj", ".sln",
    ".slnx", ".props", ".targets",
];

const BOILERPLATE_FILES: &[&str] = &[
    "GlobalUsings.cs",
    "GlobalSuppressions.cs",
    "AssemblyInfo.cs",
    "Program.Testing.cs",
    "_Imports.razor",
];

const GENERATED_FOLDERS: &[&str] = &[
    "Migrations",
    "wwwroot",
    "obj",
    "bin",
    "node_modules",
    "dist",
    "Properties",
    "public_src",
    "public",
];

const BUILD_TOOL_SCRIPTS: &[&str] = &[
    "Makefile",
    "GNUmakefile",
    "CMakeLists.txt",
    "gulpfile.js",
    "gulpfile.ts",
    "gulpHtmlcompressor.js",
    "htmlcompressor.js",
    "minify-html.js",
    "minify-js.js",
    "webpack.config.js",
    "webpack.config.ts",
    "rollup.config.js",
    "vite.config.js",
    "vite.config.ts",
    "cleanup-worker-trash.js",
    "eslint.config.js",
    "eslint.config.mjs",
    "eslint.config.cjs",
    "eslint.config.ts",
    "prettier.config.js",
    "prettier.config.mjs",
    "prettier.config.cjs",
    ".prettierrc.js",
    ".prettierrc.cjs",
    "postcss.config.js",
    "postcss.config.mjs",
    "postcss.config.cjs",
    "postcss.config.base.mjs",
    "tailwind.config.js",
    "tailwind.config.mjs",
    "tailwind.config.cjs",
    "tailwind.config.ts",
    "jest.config.js",
    "jest.config.mjs",
    "jest.config.cjs",
    "jest.config.ts",
    "jest.config.base.mjs",
    "jest.setup.js",
    "jest.setup.ts",
    "jest.polyfills.js",
    "jest.polyfills.cjs",
    "vitest.config.js",
    "vitest.config.mjs",
    "vitest.config.ts",
    "playwright.config.js",
    "playwright.config.ts",
    "cypress.config.js",
    "cypress.config.ts",
    "next.config.js",
    "next.config.mjs",
    "next.config.ts",
    "babel.config.js",
    "babel.config.cjs",
    "babel.config.mjs",
];

#[derive(Debug, Clone)]
struct ProjectInfo {
    id: String,
    name: String,
    path: String,
    is_test: bool,
    file_count: i64,
    is_build_orchestrator: bool,
    excluded_subpaths_json: String,
    kind: String,
}

#[derive(Debug, Clone)]
struct PmFile {
    path: String,
    is_test: bool,
    line_count: Option<i64>,
}

#[derive(Debug, Clone)]
struct PmSubProject {
    name: String,
    files: Vec<PmFile>,
}

#[derive(Debug, Clone)]
struct PmMethod {
    name: String,
    file_path: Option<String>,
    line: Option<i64>,
}

#[derive(Debug, Clone)]
struct PmTypeNode {
    name: String,
    sub_kind: String,
    file_path: String,
    start_line: Option<i64>,
    line_count: Option<i64>,
    is_test: bool,
    methods: Vec<PmMethod>,
}

#[derive(Debug, Clone)]
struct PmFunctionNode {
    name: String,
    file_path: String,
    start_line: Option<i64>,
    line_count: Option<i64>,
    is_test: bool,
    enclosing_type_name: Option<String>,
}

#[derive(Debug, Clone)]
struct PmSymbolEdge {
    from_file: String,
    to_file: String,
    kind: String,
    from_symbol: Option<String>,
    to_symbol: Option<String>,
    from_line: Option<i64>,
}

#[derive(Debug, Clone)]
struct PmTypeEdge {
    from_symbol: String,
    from_file: String,
    to_symbol: String,
    to_file: String,
    kind: String,
    line: Option<i64>,
    is_external_caller: bool,
}

#[derive(Debug, Clone)]
struct PmResourceLink {
    file: String,
    resource_id: String,
    resource_kind: String,
    resource_name: String,
    kind: String,
    symbol: Option<String>,
    line: Option<i64>,
}

#[derive(Debug, Clone)]
struct PmEntryPointNode {
    id: String,
    name: String,
    kind: String,
    file_path: String,
    line: Option<i64>,
    sub_kind: Option<String>,
    target_symbols: Vec<String>,
    target_files: Vec<String>,
}

#[derive(Debug, Clone)]
struct PmSample {
    from_sym: Option<String>,
    to_sym: Option<String>,
    file: String,
    line: Option<i64>,
    kind: String,
}

#[derive(Debug, Clone)]
struct PmEdge {
    source_id: String,
    target_id: String,
    count: usize,
    files: HashSet<String>,
    kinds_order: Vec<String>,
    kinds: HashMap<String, usize>,
    samples: Vec<PmSample>,
    is_resource_link: bool,
    is_circular: bool,
}

impl PmEdge {
    fn new(source_id: String, target_id: String, is_resource_link: bool) -> Self {
        Self {
            source_id,
            target_id,
            count: 0,
            files: HashSet::new(),
            kinds_order: Vec::new(),
            kinds: HashMap::new(),
            samples: Vec::new(),
            is_resource_link,
            is_circular: false,
        }
    }

    fn accumulate(&mut self, kind: &str, from_file: &str, to_file: Option<&str>) {
        self.count += 1;
        self.files.insert(from_file.to_ascii_lowercase());
        if let Some(tf) = to_file {
            self.files.insert(tf.to_ascii_lowercase());
        }
        let k = if kind.trim().is_empty() {
            "RELATED".to_owned()
        } else {
            kind.to_ascii_uppercase()
        };
        let entry = self.kinds.entry(k.clone()).or_insert(0);
        if *entry == 0 {
            self.kinds_order.push(k);
        }
        *entry += 1;
    }
}

#[derive(Debug, Clone)]
struct PmModule {
    id: String,
    name: String,
    path: String,
    node_kind_override: Option<String>,
    pm_type: Option<String>,
    sub_kind: Option<String>,
    entry_sub_kind: Option<String>,
    start_line: Option<i64>,
    bfs_depth: Option<i32>,
    methods: Vec<PmMethod>,
    implemented_interfaces: Vec<String>,
    is_root_files: bool,
    is_merged: bool,
    is_sub_project: bool,
    sub_project_id: Option<String>,
    sub_project_kind: Option<String>,
    files: Vec<String>,
    line_count: i64,
    entry_point_count: usize,
    fan_in: usize,
    fan_out: usize,
    instability: f64,
    touches_data: bool,
    data_file_count: usize,
    tier: i32,
    tier_reason: String,
    cycle_group: Option<usize>,
}

#[derive(Debug, Clone)]
struct PmResource {
    id: String,
    kind: String,
    name: String,
    tier: i32,
}

struct PmResult {
    project_id: String,
    project_name: String,
    project_path: String,
    source_root: String,
    granularity: &'static str,
    modules: Vec<PmModule>,
    resources: Vec<PmResource>,
    edges: Vec<PmEdge>,
    cycles: Vec<Vec<String>>,
    test_files_excluded: usize,
}

#[derive(Debug, Clone)]
struct ClassCandidate {
    id: String,
    name: String,
    sub_kind: String,
    primary_file: String,
    start_line: Option<i64>,
    line_count: i64,
    files: Vec<String>,
    files_low: HashSet<String>,
    methods_order: Vec<String>,
    methods: HashMap<String, PmMethod>,
    implemented_interfaces: HashSet<String>,
    implemented_interfaces_display: Vec<String>,
    entry_point_count: usize,
    external_callers_count: usize,
    touches_data: bool,
    data_file_count: usize,
    resource_link_count: usize,
    outgoing_call_count: usize,
    incoming_call_count: usize,
}

impl ClassCandidate {
    fn add_file(&mut self, fp: &str) {
        if self.files_low.insert(fp.to_ascii_lowercase()) {
            self.files.push(fp.to_owned());
        }
    }

    fn try_add_method(&mut self, m: PmMethod) {
        let low = m.name.to_ascii_lowercase();
        if !self.methods.contains_key(&low) {
            self.methods_order.push(low.clone());
            self.methods.insert(low, m);
        }
    }

    fn set_method(&mut self, m: PmMethod) {
        let low = m.name.to_ascii_lowercase();
        if !self.methods.contains_key(&low) {
            self.methods_order.push(low.clone());
        }
        self.methods.insert(low, m);
    }

    fn add_interface(&mut self, iface: &str) {
        if self
            .implemented_interfaces
            .insert(iface.to_ascii_lowercase())
        {
            self.implemented_interfaces_display.push(iface.to_owned());
        }
    }
}

/// Entry point matching C# `GetProjectMapViewAsync(projectScope)`.
pub fn build_project_map_json(ctx: &ServerContext, scope: Option<&str>) -> Result<Value, String> {
    let store = ctx.open_store()?;
    let mut warnings: Vec<String> = Vec::new();
    let projects = load_project_map_projects(&store);
    let selected = select_project_map_project(&projects, scope);

    // Serialize `metadata.projects` in exact C# order: `!IsTest`, `OrderByDescending(IsRunnableProjectKind)`, `ThenByDescending(FileCount)`
    let mut non_test_projs: Vec<&ProjectInfo> = projects.iter().filter(|p| !p.is_test).collect();
    non_test_projs.sort_by(|a, b| {
        is_runnable_kind(&b.kind)
            .cmp(&is_runnable_kind(&a.kind))
            .then_with(|| b.file_count.cmp(&a.file_count))
    });
    let proj_items: Vec<String> = non_test_projs
        .into_iter()
        .map(|p| {
            format!(
                "{{\"id\":{},\"name\":{},\"path\":{},\"files\":{}}}",
                dotnet_json_str(&p.id),
                dotnet_json_str(&p.name),
                dotnet_json_str(&p.path),
                p.file_count
            )
        })
        .collect();
    let projects_meta_json = format!("[{}]", proj_items.join(","));

    let mut metadata = BTreeMap::new();
    metadata.insert("view".into(), "ProjectMap".into());
    metadata.insert("level".into(), "C3".into());
    metadata.insert("graphType".into(), "projectmap".into());
    metadata.insert("scope".into(), scope.unwrap_or("").into());
    metadata.insert("projects".into(), projects_meta_json);

    let Some(sel) = selected else {
        let err_msg = match scope {
            Some(s) if !s.trim().is_empty() => format!("Project '{s}' not found."),
            _ => "No indexed projects found.".into(),
        };
        metadata.insert("error".into(), err_msg);
        return Ok(TopoGraph {
            nodes: Vec::new(),
            edges: Vec::new(),
            metadata,
        }
        .to_json());
    };

    let files = load_project_map_files(&store, &sel.id, &sel.name, &sel.path);
    let sub_projects = load_project_map_sub_projects(&store, &sel.id);
    let excluded_subpaths: Vec<String> =
        serde_json::from_str(&sel.excluded_subpaths_json).unwrap_or_default();

    let mut relevant_files: Vec<String> = Vec::new();
    let mut relevant_set_low: HashMap<String, String> = HashMap::new();
    for f in &files {
        let low = f.path.to_ascii_lowercase();
        if let std::collections::hash_map::Entry::Vacant(e) = relevant_set_low.entry(low) {
            e.insert(f.path.clone());
            relevant_files.push(f.path.clone());
        }
    }
    for sp in &sub_projects {
        for sf in &sp.files {
            let low = sf.path.to_ascii_lowercase();
            if let std::collections::hash_map::Entry::Vacant(e) = relevant_set_low.entry(low) {
                e.insert(sf.path.clone());
                relevant_files.push(sf.path.clone());
            }
        }
    }

    let prefix = compute_query_prefix(&sel.path, &relevant_files);

    let (
        types,
        functions,
        symbol_edges,
        type_edges,
        resource_links,
        ep_by_file,
        ep_nodes,
    ) = if let Some(fast) = try_load_project_map_data_indexed(
        &store,
        &prefix,
        sel,
        &projects,
        &sub_projects,
        &relevant_files,
        &relevant_set_low,
        &mut warnings,
    ) {
        fast
    } else {
        let (types, functions, func_id_to_type) = load_types_and_functions(
            &store,
            &prefix,
            &relevant_files,
            &relevant_set_low,
            &mut warnings,
        );
        let (symbol_edges, type_edges, lib_res_links) = load_symbol_and_type_edges(
            &store,
            &prefix,
            sel,
            &projects,
            &sub_projects,
            &relevant_files,
            &relevant_set_low,
            &func_id_to_type,
            &mut warnings,
        );
        let mut resource_links = load_resource_links(
            &store,
            &prefix,
            &relevant_files,
            &relevant_set_low,
            &func_id_to_type,
            &mut warnings,
        );
        resource_links.extend(lib_res_links);
        let (ep_by_file, ep_nodes) = load_entry_points(
            &store,
            &prefix,
            &relevant_files,
            &relevant_set_low,
            &func_id_to_type,
            &mut warnings,
        );
        (
            types,
            functions,
            symbol_edges,
            type_edges,
            resource_links,
            ep_by_file,
            ep_nodes,
        )
    };

    let pm_res = build_project_map_result(
        sel,
        &excluded_subpaths,
        &sub_projects,
        &files,
        &symbol_edges,
        &resource_links,
        &ep_by_file,
        &ep_nodes,
        &types,
        &functions,
        &type_edges,
    );

    let mut graph = TopoGraph {
        nodes: Vec::new(),
        edges: Vec::new(),
        metadata,
    };
    populate_project_map_graph(&mut graph, &pm_res);
    if !warnings.is_empty()
        && let Ok(wjson) = serde_json::to_string(&warnings)
    {
        graph.metadata.insert("warnings".into(), wjson);
    }

    Ok(graph.to_json())
}

fn is_runnable_kind(kind: &str) -> bool {
    matches!(
        parse_node_kind_canonical(kind),
        "Service" | "App" | "CliTool" | "Worker"
    )
}

fn parse_node_kind_canonical(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "service" => "Service",
        "app" | "frontendapp" => "App",
        "clitool" | "scriptproject" => "CliTool",
        "worker" => "Worker",
        "library" | "sharedlibrary" => "Library",
        "testsuite" | "test" => "TestSuite",
        "endpoint" => "Endpoint",
        "entrypoint" => "EntryPoint",
        "type" => "Type",
        "file" => "File",
        "folder" => "Folder",
        "table" => "Table",
        "topic" => "Topic",
        "externalservice" => "ExternalService",
        "database" => "Database",
        "cloudservice" => "CloudService",
        "dataset" => "DataSet",
        "procedure" => "Procedure",
        "project" => "Project",
        _ => "",
    }
}

fn load_project_map_projects(store: &GraphStore) -> Vec<ProjectInfo> {
    let empty = BTreeMap::new();
    let proj_k = NodeKind::Project.id();
    let file_k = NodeKind::File.id();
    let contains_r = RelationshipKind::Contains.id();

    let sql = format!(
        "SELECT p.id, coalesce(p.name, ''), coalesce(p.path, ''), \
                json_extract(p.properties, '$.is_test'), \
                json_extract(p.properties, '$.is_build_orchestrator'), \
                coalesce(json_extract(p.properties, '$.excluded_subpaths'), ''), \
                coalesce(json_extract(p.properties, '$.kind'), json_extract(p.properties, '$.primary_role'), json_extract(p.properties, '$.role'), 'Project'), \
                COUNT(f.nid) \
         FROM nodes p \
         LEFT JOIN edges r ON r.from_id = p.nid AND r.kind = {contains_r} \
         LEFT JOIN nodes f ON f.nid = r.to_id AND f.kind = {file_k} \
         WHERE p.kind = {proj_k} \
         GROUP BY p.id;"
    );
    let mut list: Vec<ProjectInfo> = Vec::new();
    if let Ok(res) = store.execute_sql(&sql, &empty) {
        for r in res.rows {
            let id = val_str(r.first());
            if id.is_empty() {
                continue;
            }
            list.push(ProjectInfo {
                id,
                name: val_str(r.get(1)),
                path: val_str(r.get(2)),
                is_test: val_bool(r.get(3)),
                is_build_orchestrator: val_bool(r.get(4)),
                excluded_subpaths_json: val_str(r.get(5)),
                kind: val_str(r.get(6)),
                file_count: val_i64(r.get(7)).unwrap_or(0),
            });
        }
    }

    if list.iter().any(|p| p.file_count == 0) {
        let sql_f = format!(
            "SELECT coalesce(json_extract(f.properties, '$.project_name'), ''), COUNT(f.nid) \
             FROM nodes f WHERE f.kind = {file_k} \
             GROUP BY json_extract(f.properties, '$.project_name');"
        );
        if let Ok(res) = store.execute_sql(&sql_f, &empty) {
            let mut by_name: HashMap<String, i64> = HashMap::new();
            for r in res.rows {
                let nm = val_str(r.first());
                let cnt = val_i64(r.get(1)).unwrap_or(0);
                if !nm.is_empty() {
                    by_name.insert(nm.to_ascii_lowercase(), cnt);
                }
            }
            for p in &mut list {
                if p.file_count == 0
                    && let Some(&c) = by_name.get(&p.name.to_ascii_lowercase())
                    && c > 0
                {
                    p.file_count = c;
                }
            }
        }
    }

    let sql_parents = format!(
        "SELECT p.id, coalesce(p.name, ''), coalesce(p.path, ''), \
                json_extract(p.properties, '$.is_test'), \
                json_extract(p.properties, '$.is_build_orchestrator'), \
                coalesce(json_extract(p.properties, '$.excluded_subpaths'), ''), \
                coalesce(json_extract(p.properties, '$.kind'), json_extract(p.properties, '$.primary_role'), json_extract(p.properties, '$.role'), 'Project'), \
                COUNT(sub.nid) \
         FROM nodes p \
         JOIN edges r ON r.from_id = p.nid AND r.kind = {contains_r} \
         JOIN nodes sub ON sub.nid = r.to_id AND sub.kind = {proj_k} \
         WHERE p.kind = {proj_k} \
         GROUP BY p.id;"
    );
    if let Ok(res) = store.execute_sql(&sql_parents, &empty) {
        let mut existing: HashSet<String> =
            list.iter().map(|p| p.id.to_ascii_lowercase()).collect();
        for r in res.rows {
            let id = val_str(r.first());
            if !id.is_empty() && existing.insert(id.to_ascii_lowercase()) {
                list.push(ProjectInfo {
                    id,
                    name: val_str(r.get(1)),
                    path: val_str(r.get(2)),
                    is_test: val_bool(r.get(3)),
                    is_build_orchestrator: val_bool(r.get(4)),
                    excluded_subpaths_json: val_str(r.get(5)),
                    kind: val_str(r.get(6)),
                    file_count: val_i64(r.get(7)).unwrap_or(1),
                });
            }
        }
    }

    list
}

fn select_project_map_project<'a>(
    projects: &'a [ProjectInfo],
    scope: Option<&str>,
) -> Option<&'a ProjectInfo> {
    let Some(raw_sc) = scope.filter(|s| !s.trim().is_empty()) else {
        let mut non_test: Vec<&ProjectInfo> = projects.iter().filter(|p| !p.is_test).collect();
        non_test.sort_by(|a, b| {
            is_runnable_kind(&b.kind)
                .cmp(&is_runnable_kind(&a.kind))
                .then_with(|| b.file_count.cmp(&a.file_count))
        });
        return non_test
            .first()
            .copied()
            .or_else(|| projects.iter().max_by_key(|p| p.file_count));
    };

    let s = raw_sc.trim().replace('\\', "/");
    let s = s.trim_end_matches('/');
    projects
        .iter()
        .find(|p| p.id.eq_ignore_ascii_case(raw_sc))
        .or_else(|| projects.iter().find(|p| p.name.eq_ignore_ascii_case(s)))
        .or_else(|| {
            projects.iter().find(|p| {
                p.path
                    .replace('\\', "/")
                    .trim_end_matches('/')
                    .eq_ignore_ascii_case(s)
            })
        })
        .or_else(|| {
            projects.iter().filter(|p| !p.is_test).find(|p| {
                p.path
                    .replace('\\', "/")
                    .trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .is_some_and(|last| last.eq_ignore_ascii_case(s))
            })
        })
}

fn compute_prefix_upper_bound(prefix: &str) -> Option<String> {
    if prefix.is_empty() {
        return None;
    }
    let bytes = prefix.as_bytes();
    let last = *bytes.last()?;
    if last >= 0x7f {
        return None;
    }
    let mut out = bytes.to_vec();
    *out.last_mut()? = last + 1;
    String::from_utf8(out).ok()
}

struct PmRawNode {
    kind: i32,
    id: String,
    name: String,
    file_path: String,
    path: String,
    start_line: Option<i64>,
    line_count: Option<i64>,
    is_test: bool,
    sub_kind: String,
    entry_sub_kind: String,
    project_name: String,
    data_type: String,
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn try_load_project_map_data_indexed(
    store: &GraphStore,
    prefix: &str,
    sel: &ProjectInfo,
    all_projects: &[ProjectInfo],
    sub_projects: &[PmSubProject],
    proj_files: &[String],
    proj_file_map: &HashMap<String, String>,
    warnings: &mut Vec<String>,
) -> Option<(
    Vec<PmTypeNode>,
    Vec<PmFunctionNode>,
    Vec<PmSymbolEdge>,
    Vec<PmTypeEdge>,
    Vec<PmResourceLink>,
    HashMap<String, usize>,
    Vec<PmEntryPointNode>,
)> {
    let prefix_hi = compute_prefix_upper_bound(prefix)?;
    let type_k = NodeKind::Type.id();
    let func_k = NodeKind::Function.id();
    let file_k = NodeKind::File.id();
    let ep_k = NodeKind::Endpoint.id();
    let entry_k = NodeKind::EntryPoint.id();
    let qry_k = NodeKind::Query.id();
    let member_k = NodeKind::Member.id();
    let tbl_k = NodeKind::Table.id();
    let db_schema_k = NodeKind::DbSchema.id();

    let scope_kinds_sql = node_kinds_in_sql(&[
        NodeKind::Type,
        NodeKind::Function,
        NodeKind::File,
        NodeKind::Endpoint,
        NodeKind::EntryPoint,
        NodeKind::Query,
    ]);

    let mut range_params = BTreeMap::new();
    range_params.insert("prefix".into(), json!(prefix));
    range_params.insert("prefixHi".into(), json!(&prefix_hi));

    // Fast probe: confirm this graph uses relative prefix-indexed paths (not leading-slash/absolute paths).
    let probe_sql = format!(
        "SELECT 1 FROM nodes WHERE kind IN ({type_k},{func_k},{file_k}) AND file_path >= @prefix AND file_path < @prefixHi \
         UNION ALL \
         SELECT 1 FROM nodes WHERE kind IN ({type_k},{func_k},{file_k}) AND path >= @prefix AND path < @prefixHi \
         LIMIT 1;"
    );
    let probe_ok = store
        .execute_sql(&probe_sql, &range_params)
        .map(|r| !r.rows.is_empty())
        .unwrap_or(false);
    if !probe_ok {
        return None;
    }

    // 1. Single indexed range scan for all project-scoped nodes (Type, Function, File, Endpoint, EntryPoint, Query).
    let def_in_k = RelationshipKind::DeclaredIn.id();
    let scope_nodes_sql = format!(
        "SELECT nid, kind, id, coalesce(name, ''), coalesce(file_path, path, ''), coalesce(path, ''), \
                json_extract(properties, '$.start_line'), \
                coalesce(json_extract(properties, '$.line_count'), json_extract(properties, '$.loc')), \
                json_extract(properties, '$.is_test'), \
                coalesce(json_extract(properties, '$.sub_kind'), json_extract(properties, '$.kind'), json_extract(properties, '$.type_kind'), ''), \
                coalesce(json_extract(properties, '$.protocol'), json_extract(properties, '$.entry_type'), json_extract(properties, '$.http_method'), '') \
         FROM nodes WHERE kind IN ({scope_kinds_sql}) AND file_path >= @prefix AND file_path < @prefixHi \
         UNION \
         SELECT nid, kind, id, coalesce(name, ''), coalesce(file_path, path, ''), coalesce(path, ''), \
                json_extract(properties, '$.start_line'), \
                coalesce(json_extract(properties, '$.line_count'), json_extract(properties, '$.loc')), \
                json_extract(properties, '$.is_test'), \
                coalesce(json_extract(properties, '$.sub_kind'), json_extract(properties, '$.kind'), json_extract(properties, '$.type_kind'), ''), \
                coalesce(json_extract(properties, '$.protocol'), json_extract(properties, '$.entry_type'), json_extract(properties, '$.http_method'), '') \
         FROM nodes WHERE kind IN ({scope_kinds_sql}) AND path >= @prefix AND path < @prefixHi \
         UNION \
         SELECT n.nid, n.kind, n.id, coalesce(n.name, ''), coalesce(n.file_path, f.path, ''), coalesce(n.path, f.path, ''), \
                json_extract(n.properties, '$.start_line'), \
                coalesce(json_extract(n.properties, '$.line_count'), json_extract(n.properties, '$.loc')), \
                json_extract(n.properties, '$.is_test'), \
                coalesce(json_extract(n.properties, '$.sub_kind'), json_extract(n.properties, '$.kind'), json_extract(n.properties, '$.type_kind'), ''), \
                coalesce(json_extract(n.properties, '$.protocol'), json_extract(n.properties, '$.entry_type'), json_extract(n.properties, '$.http_method'), '') \
         FROM nodes f \
         JOIN edges df ON df.to_id = f.nid AND df.kind = {def_in_k} \
         JOIN nodes n ON n.nid = df.from_id \
         WHERE f.kind = {file_k} AND f.path >= @prefix AND f.path < @prefixHi AND n.kind IN ({scope_kinds_sql});"
    );
    let scope_rows = match store.execute_sql(&scope_nodes_sql, &range_params) {
        Ok(res) => res.rows,
        Err(e) => {
            warnings.push(format!("indexed project scope nodes: {e}"));
            return None;
        }
    };

    let mut scope_nodes: HashMap<i64, PmRawNode> = HashMap::with_capacity(scope_rows.len());
    for r in scope_rows {
        let nid = val_i64(r.first()).unwrap_or(0);
        if nid <= 0 {
            continue;
        }
        scope_nodes.insert(
            nid,
            PmRawNode {
                kind: val_i64(r.get(1)).unwrap_or(0) as i32,
                id: val_str(r.get(2)),
                name: val_str(r.get(3)),
                file_path: val_str(r.get(4)),
                path: val_str(r.get(5)),
                start_line: val_i64(r.get(6)),
                line_count: val_i64(r.get(7)),
                is_test: val_bool(r.get(8)),
                sub_kind: val_str(r.get(9)),
                entry_sub_kind: val_str(r.get(10)),
                project_name: String::new(),
                data_type: String::new(),
            },
        );
    }

    // 2. Single materialized-CTE pass over incident edges using `idx_edges_from_kind_to` & `idx_edges_to_kind_from`.
    let out_rel_sql = rel_kinds_in_sql(&[
        RelationshipKind::Calls,
        RelationshipKind::UsesType,
        RelationshipKind::Implements,
        RelationshipKind::InheritsFrom,
        RelationshipKind::Triggers,
        RelationshipKind::Instantiates,
        RelationshipKind::HasMethod,
        RelationshipKind::Defines,
        RelationshipKind::Contains,
        RelationshipKind::HasMember,
        RelationshipKind::Exposes,
        RelationshipKind::ExposedBy,
        RelationshipKind::ImplementedBy,
        RelationshipKind::ReadsFrom,
        RelationshipKind::WritesTo,
        RelationshipKind::UsesDb,
        RelationshipKind::PersistedIn,
        RelationshipKind::Publishes,
        RelationshipKind::SubscribesTo,
        RelationshipKind::QueriesDb,
        RelationshipKind::UsesApi,
        RelationshipKind::UsesCloud,
        RelationshipKind::ServiceCall,
        RelationshipKind::CallsEndpoint,
        RelationshipKind::DependsOn,
        RelationshipKind::AccessedBy,
        RelationshipKind::TransitivelyCalls,
    ]);
    let in_rel_sql = rel_kinds_in_sql(&[
        RelationshipKind::Calls,
        RelationshipKind::UsesType,
        RelationshipKind::Implements,
        RelationshipKind::InheritsFrom,
        RelationshipKind::Triggers,
        RelationshipKind::Instantiates,
        RelationshipKind::ExposedBy,
        RelationshipKind::ImplementedBy,
        RelationshipKind::AccessedBy,
        RelationshipKind::TransitivelyCalls,
        RelationshipKind::ReadsFrom,
        RelationshipKind::WritesTo,
        RelationshipKind::UsesDb,
        RelationshipKind::PersistedIn,
        RelationshipKind::Publishes,
        RelationshipKind::SubscribesTo,
        RelationshipKind::QueriesDb,
        RelationshipKind::UsesApi,
        RelationshipKind::UsesCloud,
        RelationshipKind::ServiceCall,
        RelationshipKind::CallsEndpoint,
        RelationshipKind::DependsOn,
        RelationshipKind::Contains,
        RelationshipKind::Defines,
    ]);
    let allowed_neighbor_kinds_sql = node_kinds_in_sql(&[
        NodeKind::Type,
        NodeKind::Function,
        NodeKind::Member,
        NodeKind::File,
        NodeKind::Endpoint,
        NodeKind::EntryPoint,
        NodeKind::Query,
        NodeKind::Table,
        NodeKind::Database,
        NodeKind::DbSchema,
        NodeKind::Topic,
        NodeKind::ExternalService,
        NodeKind::CloudService,
        NodeKind::DataSet,
        NodeKind::Procedure,
    ]);
    let edges_sql = format!(
        "WITH pm AS MATERIALIZED ( \
           SELECT nid FROM nodes WHERE kind IN ({scope_kinds_sql}) AND file_path >= @prefix AND file_path < @prefixHi \
           UNION \
           SELECT nid FROM nodes WHERE kind IN ({scope_kinds_sql}) AND path >= @prefix AND path < @prefixHi \
           UNION \
           SELECT n.nid FROM nodes f \
           JOIN edges df ON df.to_id = f.nid AND df.kind = {def_in_k} \
           JOIN nodes n ON n.nid = df.from_id \
           WHERE f.kind = {file_k} AND f.path >= @prefix AND f.path < @prefixHi AND n.kind IN ({scope_kinds_sql}) \
         ) \
         SELECT r.from_id, r.to_id, r.kind FROM pm \
         JOIN edges r ON r.from_id = pm.nid \
         JOIN nodes nt ON nt.nid = r.to_id \
         WHERE r.kind IN ({out_rel_sql}) AND nt.kind IN ({allowed_neighbor_kinds_sql}) \
         UNION ALL \
         SELECT r.from_id, r.to_id, r.kind FROM pm \
         JOIN edges r ON r.to_id = pm.nid \
         JOIN nodes nf ON nf.nid = r.from_id \
         WHERE r.kind IN ({in_rel_sql}) AND nf.kind IN ({allowed_neighbor_kinds_sql});"
    );
    let edge_rows = match store.execute_sql(&edges_sql, &range_params) {
        Ok(res) => res.rows,
        Err(e) => {
            warnings.push(format!("indexed project edges: {e}"));
            return None;
        }
    };

    let mut raw_edges: Vec<(i64, i64, i32)> = Vec::with_capacity(edge_rows.len());
    let mut seen_edge_triples: HashSet<(i64, i64, i32)> = HashSet::with_capacity(edge_rows.len());
    let mut ext_nids: HashSet<i64> = HashSet::new();
    for r in edge_rows {
        let f = val_i64(r.first()).unwrap_or(0);
        let t = val_i64(r.get(1)).unwrap_or(0);
        let k = val_i64(r.get(2)).unwrap_or(0) as i32;
        if f <= 0 || t <= 0 || !seen_edge_triples.insert((f, t, k)) {
            continue;
        }
        if !scope_nodes.contains_key(&f) {
            ext_nids.insert(f);
        }
        if !scope_nodes.contains_key(&t) {
            ext_nids.insert(t);
        }
        raw_edges.push((f, t, k));
    }

    // 3. Batch-fetch metadata for external/neighbor nodes by primary key `nid`.
    let mut ext_nodes: HashMap<i64, PmRawNode> = HashMap::with_capacity(ext_nids.len());
    let mut ext_list: Vec<i64> = ext_nids.into_iter().collect();
    ext_list.sort_unstable();
    let empty_params = BTreeMap::new();
    for chunk in ext_list.chunks(500) {
        let in_sql = chunk
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let n_fp = ce_ontology::node_file_path_sql("n");
        let sql = format!(
            "SELECT n.nid, n.kind, n.id, coalesce(n.name, ''), coalesce({n_fp}, n.path, ''), coalesce(n.path, ''), \
                    json_extract(n.properties, '$.start_line'), \
                    json_extract(n.properties, '$.is_test'), \
                    coalesce(json_extract(n.properties, '$.project_name'), ''), \
                    coalesce(json_extract(n.properties, '$.data_type'), ''), \
                    coalesce(json_extract(n.properties, '$.protocol'), json_extract(n.properties, '$.entry_type'), json_extract(n.properties, '$.http_method'), '') \
             FROM nodes n WHERE n.nid IN ({in_sql});"
        );
        if let Ok(res) = store.execute_sql(&sql, &empty_params) {
            for r in res.rows {
                let nid = val_i64(r.first()).unwrap_or(0);
                if nid <= 0 {
                    continue;
                }
                ext_nodes.insert(
                    nid,
                    PmRawNode {
                        kind: val_i64(r.get(1)).unwrap_or(0) as i32,
                        id: val_str(r.get(2)),
                        name: val_str(r.get(3)),
                        file_path: val_str(r.get(4)),
                        path: val_str(r.get(5)),
                        start_line: val_i64(r.get(6)),
                        line_count: None,
                        is_test: val_bool(r.get(7)),
                        sub_kind: String::new(),
                        entry_sub_kind: val_str(r.get(10)),
                        project_name: val_str(r.get(8)),
                        data_type: val_str(r.get(9)),
                    },
                );
            }
        }
    }

    let get_node = |nid: i64| -> Option<&PmRawNode> {
        scope_nodes.get(&nid).or_else(|| ext_nodes.get(&nid))
    };

    // 4. Optional 2-hop lookup for external `Query -> Table` and `File -> DbSchema -> Table`
    let mut extra_from_nids: HashSet<i64> = HashSet::new();
    let contains_r = RelationshipKind::Contains.id();
    for &(f, t, rk) in &raw_edges {
        if let Some(fn_node) = get_node(f)
            && fn_node.kind == qry_k
            && !scope_nodes.contains_key(&f)
        {
            extra_from_nids.insert(f);
        }
        if let Some(tn_node) = get_node(t)
            && tn_node.kind == qry_k
            && !scope_nodes.contains_key(&t)
        {
            extra_from_nids.insert(t);
        }
        if rk == contains_r
            && let Some(fn_node) = scope_nodes.get(&f)
            && fn_node.kind == file_k
            && let Some(tn_node) = ext_nodes.get(&t)
            && tn_node.kind == db_schema_k
        {
            extra_from_nids.insert(t);
        }
    }
    let mut query_to_tables: HashMap<i64, Vec<(i64, i32)>> = HashMap::new();
    let mut schema_to_tables: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut extra_tbl_nids: HashSet<i64> = HashSet::new();
    for &(f, t, rk) in &raw_edges {
        if let Some(fn_node) = get_node(f)
            && fn_node.kind == qry_k
            && let Some(tn_node) = get_node(t)
            && tn_node.kind == tbl_k
        {
            query_to_tables.entry(f).or_default().push((t, rk));
        }
    }
    if !extra_from_nids.is_empty() {
        let mut list: Vec<i64> = extra_from_nids.into_iter().collect();
        list.sort_unstable();
        for chunk in list.chunks(500) {
            let in_sql = chunk
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "SELECT r.from_id, r.to_id, r.kind FROM edges r \
                 JOIN nodes res ON res.nid = r.to_id AND res.kind = {tbl_k} \
                 WHERE r.from_id IN ({in_sql});"
            );
            if let Ok(res) = store.execute_sql(&sql, &empty_params) {
                for r in res.rows {
                    let f = val_i64(r.first()).unwrap_or(0);
                    let t = val_i64(r.get(1)).unwrap_or(0);
                    let rk = val_i64(r.get(2)).unwrap_or(0) as i32;
                    if f <= 0 || t <= 0 {
                        continue;
                    }
                    if !scope_nodes.contains_key(&t) && !ext_nodes.contains_key(&t) {
                        extra_tbl_nids.insert(t);
                    }
                    if get_node(f).is_some_and(|n| n.kind == db_schema_k) {
                        if rk == contains_r {
                            schema_to_tables.entry(f).or_default().push(t);
                        }
                    } else {
                        query_to_tables.entry(f).or_default().push((t, rk));
                    }
                }
            }
        }
        if !extra_tbl_nids.is_empty() {
            let mut tlist: Vec<i64> = extra_tbl_nids.into_iter().collect();
            tlist.sort_unstable();
            for chunk in tlist.chunks(500) {
                let in_sql = chunk
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!(
                    "SELECT nid, kind, id, coalesce(name, '') FROM nodes WHERE nid IN ({in_sql});"
                );
                if let Ok(res) = store.execute_sql(&sql, &empty_params) {
                    for r in res.rows {
                        let nid = val_i64(r.first()).unwrap_or(0);
                        if nid <= 0 {
                            continue;
                        }
                        ext_nodes.insert(
                            nid,
                            PmRawNode {
                                kind: val_i64(r.get(1)).unwrap_or(tbl_k as i64) as i32,
                                id: val_str(r.get(2)),
                                name: val_str(r.get(3)),
                                file_path: String::new(),
                                path: String::new(),
                                start_line: None,
                                line_count: None,
                                is_test: false,
                                sub_kind: String::new(),
                                entry_sub_kind: String::new(),
                                project_name: String::new(),
                                data_type: String::new(),
                            },
                        );
                    }
                }
            }
        }
    }

    // 5. Assemble types, functions, methods, edges, resource links, and entry points in memory!
    let get_node = |nid: i64| -> Option<&PmRawNode> {
        scope_nodes.get(&nid).or_else(|| ext_nodes.get(&nid))
    };

    let method_rel_ids: HashSet<i32> = [
        RelationshipKind::HasMethod.id(),
        RelationshipKind::Defines.id(),
        RelationshipKind::Contains.id(),
        RelationshipKind::HasMember.id(),
    ]
    .into_iter()
    .collect();
    let lifted_rel_ids: HashSet<i32> = LIFTED_REL_KINDS.iter().map(|r| r.id()).collect();
    let res_kind_ids: HashSet<i32> = RESOURCE_NODE_KINDS.iter().map(|k| k.id()).collect();
    let excl_s_ids: HashSet<i32> = [
        NodeKind::Project.id(),
        NodeKind::Database.id(),
        NodeKind::Domain.id(),
    ]
    .into_iter()
    .collect();
    let acc_rel_ids: HashSet<i32> = [
        RelationshipKind::AccessedBy.id(),
        RelationshipKind::TransitivelyCalls.id(),
    ]
    .into_iter()
    .collect();
    let ep_out_rel_ids: HashSet<i32> = [
        RelationshipKind::Triggers.id(),
        RelationshipKind::ExposedBy.id(),
        RelationshipKind::Calls.id(),
        RelationshipKind::ImplementedBy.id(),
    ]
    .into_iter()
    .collect();
    let ep_in_rel_ids: HashSet<i32> = [
        RelationshipKind::Implements.id(),
        RelationshipKind::Exposes.id(),
    ]
    .into_iter()
    .collect();

    // 5a. Type methods & func_id_to_type
    let mut type_methods: HashMap<String, Vec<PmMethod>> = HashMap::new();
    let mut func_id_to_type: HashMap<String, String> = HashMap::new();
    for &(f, t, rk) in &raw_edges {
        if !method_rel_ids.contains(&rk) {
            continue;
        }
        let Some(tn) = scope_nodes.get(&f) else {
            continue;
        };
        if tn.kind != type_k {
            continue;
        }
        let Some(fn_node) = get_node(t) else {
            continue;
        };
        if fn_node.kind != func_k {
            continue;
        }
        let tname = strip_generic_arity(&tn.name);
        if !tn.id.is_empty() && !fn_node.name.is_empty() {
            let fn_file =
                resolve_symbol_file_path(&fn_node.file_path, "", prefix, proj_files, proj_file_map);
            type_methods
                .entry(tn.id.to_ascii_lowercase())
                .or_default()
                .push(PmMethod {
                    name: fn_node.name.clone(),
                    file_path: if fn_file.is_empty() {
                        None
                    } else {
                        Some(fn_file)
                    },
                    line: fn_node.start_line,
                });
        }
        if !fn_node.id.is_empty() && !tname.is_empty() {
            func_id_to_type.insert(fn_node.id.to_ascii_lowercase(), tname);
        }
    }

    // 5b. Types & Functions & type_to_files map
    let mut types: Vec<PmTypeNode> = Vec::new();
    let mut functions: Vec<PmFunctionNode> = Vec::new();
    let mut type_to_files: HashMap<String, Vec<String>> = HashMap::new();

    for n in scope_nodes.values() {
        if n.kind == type_k {
            let t_name = strip_generic_arity(&n.name);
            let t_file =
                resolve_symbol_file_path(&n.file_path, &n.path, prefix, proj_files, proj_file_map);
            if t_name.is_empty() || t_file.is_empty() {
                continue;
            }
            let list = type_to_files.entry(t_name.clone()).or_default();
            if !list.iter().any(|f| f.eq_ignore_ascii_case(&t_file)) {
                list.push(t_file.clone());
            }
            let sub_kind =
                canonicalize_type_kind(if n.sub_kind.is_empty() { "class" } else { &n.sub_kind });
            let methods = type_methods
                .get(&n.id.to_ascii_lowercase())
                .cloned()
                .unwrap_or_default();
            types.push(PmTypeNode {
                name: t_name,
                sub_kind: sub_kind.into(),
                file_path: t_file,
                start_line: n.start_line,
                line_count: n.line_count,
                is_test: n.is_test,
                methods,
            });
        } else if n.kind == func_k {
            let fn_file =
                resolve_symbol_file_path(&n.file_path, &n.path, prefix, proj_files, proj_file_map);
            if n.name.is_empty() || fn_file.is_empty() {
                continue;
            }
            let enc_type = func_id_to_type.get(&n.id.to_ascii_lowercase()).cloned();
            functions.push(PmFunctionNode {
                name: n.name.clone(),
                file_path: fn_file,
                start_line: n.start_line,
                line_count: n.line_count,
                is_test: n.is_test,
                enclosing_type_name: enc_type.filter(|s| !s.is_empty()),
            });
        }
    }

    // 5c. Intra-project symbol & type edges + Member USES_TYPE + Cross-project out/in
    let mut symbol_edges: Vec<PmSymbolEdge> = Vec::new();
    let mut type_edges: Vec<PmTypeEdge> = Vec::new();
    let mut resource_links: Vec<PmResourceLink> = Vec::new();

    let sub_names: HashSet<String> = sub_projects
        .iter()
        .map(|s| s.name.to_ascii_lowercase())
        .collect();
    let mut non_test_by_name: HashMap<String, &ProjectInfo> = HashMap::new();
    for p in all_projects {
        if !p.is_test
            && !p.name.is_empty()
            && !sub_names.contains(&p.name.to_ascii_lowercase())
        {
            non_test_by_name
                .entry(p.name.to_ascii_lowercase())
                .or_insert(p);
        }
    }

    let has_member_r = RelationshipKind::HasMember.id();
    let mut seen_member_edges: HashSet<(String, String, String, String)> = HashSet::new();
    let mut intra_count = 0usize;
    let mut cross_out_count = 0usize;
    let mut cross_in_count = 0usize;

    for &(f, t, rk) in &raw_edges {
        let in_f = scope_nodes.get(&f);
        let in_t = scope_nodes.get(&t);

        // Intra-project lifted edges
        if lifted_rel_ids.contains(&rk) {
            if let (Some(a), Some(b)) = (in_f, in_t) {
                if intra_count < EDGE_ROW_LIMIT {
                    intra_count += 1;
                    let from_file = resolve_symbol_file_path(
                        &a.file_path,
                        &a.path,
                        prefix,
                        proj_files,
                        proj_file_map,
                    );
                    let to_file = resolve_symbol_file_path(
                        &b.file_path,
                        &b.path,
                        prefix,
                        proj_files,
                        proj_file_map,
                    );
                    if !from_file.is_empty() && !to_file.is_empty() {
                        let from_sym = func_id_to_type
                            .get(&a.id.to_ascii_lowercase())
                            .cloned()
                            .unwrap_or_else(|| a.name.clone());
                        let to_sym = func_id_to_type
                            .get(&b.id.to_ascii_lowercase())
                            .cloned()
                            .unwrap_or_else(|| b.name.clone());
                        let kind = decode_rel_kind(rk).unwrap_or("CALLS").to_owned();
                        if !from_file.eq_ignore_ascii_case(&to_file) {
                            symbol_edges.push(PmSymbolEdge {
                                from_file: from_file.clone(),
                                to_file: to_file.clone(),
                                kind: kind.clone(),
                                from_symbol: Some(from_sym.clone()),
                                to_symbol: Some(to_sym.clone()),
                                from_line: a.start_line,
                            });
                        }
                        if !from_sym.eq_ignore_ascii_case(&to_sym)
                            || !from_file.eq_ignore_ascii_case(&to_file)
                        {
                            type_edges.push(PmTypeEdge {
                                from_symbol: from_sym,
                                from_file,
                                to_symbol: to_sym,
                                to_file,
                                kind,
                                line: a.start_line,
                                is_external_caller: false,
                            });
                        }
                    }
                }
            } else if !sel.name.is_empty() {
                if let (Some(a), Some(b)) = (in_f, ext_nodes.get(&t))
                    && cross_out_count < 50_000
                    && !b.project_name.is_empty()
                    && b.project_name != sel.name
                    && !b.is_test
                    && (sel.is_test || !a.is_test)
                {
                    cross_out_count += 1;
                    if let Some(&t_proj) =
                        non_test_by_name.get(&b.project_name.to_ascii_lowercase())
                    {
                        let from_file = resolve_symbol_file_path(
                            &a.file_path,
                            &a.path,
                            prefix,
                            proj_files,
                            proj_file_map,
                        );
                        if !from_file.is_empty() && !is_ignored_pm_file(&from_file) {
                            let from_sym = func_id_to_type
                                .get(&a.id.to_ascii_lowercase())
                                .cloned()
                                .unwrap_or_else(|| a.name.clone());
                            let kind = decode_rel_kind(rk).unwrap_or("CALLS").to_owned();
                            resource_links.push(PmResourceLink {
                                file: from_file,
                                resource_id: t_proj.id.clone(),
                                resource_kind: "Library".into(),
                                resource_name: t_proj.name.clone(),
                                kind,
                                symbol: Some(from_sym),
                                line: a.start_line,
                            });
                        }
                    }
                } else if let (Some(a), Some(b)) = (ext_nodes.get(&f), in_t)
                    && cross_in_count < 50_000
                    && !a.project_name.is_empty()
                    && a.project_name != sel.name
                    && !a.is_test
                {
                    cross_in_count += 1;
                    let to_file = resolve_symbol_file_path(
                        &b.file_path,
                        &b.path,
                        prefix,
                        proj_files,
                        proj_file_map,
                    );
                    let to_sym = func_id_to_type
                        .get(&b.id.to_ascii_lowercase())
                        .cloned()
                        .unwrap_or_else(|| b.name.clone());
                    if !to_sym.is_empty() || !to_file.is_empty() {
                        type_edges.push(PmTypeEdge {
                            from_symbol: String::new(),
                            from_file: String::new(),
                            to_symbol: to_sym,
                            to_file,
                            kind: "CALLS".into(),
                            line: None,
                            is_external_caller: true,
                        });
                    }
                }
            }
        }

        // Synthesize USES_TYPE from Type -[:HAS_MEMBER]-> Member(data_type)
        if rk == has_member_r
            && !type_to_files.is_empty()
            && let Some(tn) = in_f
            && tn.kind == type_k
            && let Some(mn) = ext_nodes.get(&t)
            && mn.kind == member_k
            && !mn.data_type.is_empty()
        {
            let from_name = strip_generic_arity(&tn.name);
            let from_file = resolve_symbol_file_path(
                &tn.file_path,
                &tn.path,
                prefix,
                proj_files,
                proj_file_map,
            );
            if !from_file.is_empty() {
                for tok in extract_type_identifiers(&mn.data_type) {
                    let Some(target_files) = type_to_files.get(&tok) else {
                        continue;
                    };
                    for to_file in target_files {
                        if seen_member_edges.insert((
                            from_file.clone(),
                            to_file.clone(),
                            from_name.clone(),
                            tok.clone(),
                        )) {
                            if !from_file.eq_ignore_ascii_case(to_file) {
                                symbol_edges.push(PmSymbolEdge {
                                    from_file: from_file.clone(),
                                    to_file: to_file.clone(),
                                    kind: "USES_TYPE".into(),
                                    from_symbol: Some(from_name.clone()),
                                    to_symbol: Some(tok.clone()),
                                    from_line: mn.start_line,
                                });
                            }
                            if !from_name.eq_ignore_ascii_case(&tok) {
                                type_edges.push(PmTypeEdge {
                                    from_symbol: from_name.clone(),
                                    from_file: from_file.clone(),
                                    to_symbol: tok.clone(),
                                    to_file: to_file.clone(),
                                    kind: "USES_TYPE".into(),
                                    line: mn.start_line,
                                    is_external_caller: false,
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    if intra_count >= EDGE_ROW_LIMIT {
        warnings.push(format!("Symbol edges truncated at {EDGE_ROW_LIMIT} rows."));
    }

    // 5d. Resource links (direct inbound/outbound, query->table, ddl file->table)
    let mut push_res_link = |s: &PmRawNode, res: &PmRawNode, rk: i32| {
        let norm_file =
            resolve_symbol_file_path(&s.file_path, &s.path, prefix, proj_files, proj_file_map);
        if norm_file.is_empty() || is_ignored_pm_file(&norm_file) || res.id.is_empty() {
            return;
        }
        let rk_str = decode_node_kind(res.kind).unwrap_or("Table").to_owned();
        let rel_str = decode_rel_kind(rk).unwrap_or("USES").to_owned();
        let sym = func_id_to_type
            .get(&s.id.to_ascii_lowercase())
            .cloned()
            .unwrap_or_else(|| s.name.clone());
        resource_links.push(PmResourceLink {
            file: norm_file,
            resource_id: res.id.clone(),
            resource_kind: rk_str,
            resource_name: if res.name.is_empty() {
                res.id.clone()
            } else {
                res.name.clone()
            },
            kind: rel_str,
            symbol: if sym.is_empty() { None } else { Some(sym) },
            line: s.start_line,
        });
    };

    let defines_r = RelationshipKind::Defines.id();
    for &(f, t, rk) in &raw_edges {
        if let Some(s) = scope_nodes.get(&t)
            && !excl_s_ids.contains(&s.kind)
            && let Some(res) = get_node(f)
        {
            if res_kind_ids.contains(&res.kind) {
                push_res_link(s, res, rk);
            } else if res.kind == qry_k
                && acc_rel_ids.contains(&rk)
                && let Some(tbls) = query_to_tables.get(&f)
            {
                for &(tnid, trk) in tbls {
                    if let Some(tbl) = get_node(tnid) {
                        push_res_link(s, tbl, trk);
                    }
                }
            }
        }
        if let Some(s) = scope_nodes.get(&f)
            && !excl_s_ids.contains(&s.kind)
            && let Some(res) = get_node(t)
        {
            if res_kind_ids.contains(&res.kind) {
                push_res_link(s, res, rk);
            } else if res.kind == qry_k
                && let Some(tbls) = query_to_tables.get(&t)
            {
                for &(tnid, trk) in tbls {
                    if let Some(tbl) = get_node(tnid) {
                        push_res_link(s, tbl, trk);
                    }
                }
            } else if s.kind == file_k
                && rk == contains_r
                && res.kind == db_schema_k
                && let Some(tbls) = schema_to_tables.get(&t)
            {
                for &tnid in tbls {
                    if let Some(tbl) = get_node(tnid) {
                        push_res_link(s, tbl, defines_r);
                    }
                }
            }
        }
    }

    // 5e. Entry points (outbound from Endpoint/EntryPoint, inbound to Endpoint/EntryPoint, and direct)
    let mut ep_order: Vec<String> = Vec::new();
    let mut ep_map: HashMap<String, PmEntryPointNode> = HashMap::new();
    let mut file_ep_pairs: HashMap<String, HashSet<String>> = HashMap::new();

    let mut register_ep = |e: &PmRawNode, target_sym: Option<String>, target_file: Option<String>| {
        if e.id.is_empty() {
            return;
        }
        let low = e.id.to_ascii_lowercase();
        let entry = ep_map.entry(low.clone()).or_insert_with(|| {
            ep_order.push(low.clone());
            let parsed_sk = if e.entry_sub_kind.trim().is_empty() {
                None
            } else {
                Some(canonicalize_entry_point_type(&e.entry_sub_kind).to_owned())
            };
            let ekind = decode_node_kind(e.kind).unwrap_or("EntryPoint").to_owned();
            PmEntryPointNode {
                id: e.id.clone(),
                name: if e.name.is_empty() {
                    e.id.clone()
                } else {
                    e.name.clone()
                },
                kind: ekind,
                file_path: e.file_path.clone(),
                line: e.start_line,
                sub_kind: parsed_sk,
                target_symbols: Vec::new(),
                target_files: Vec::new(),
            }
        });
        if let Some(ts) = target_sym
            && !ts.is_empty()
            && !entry
                .target_symbols
                .iter()
                .any(|x| x.eq_ignore_ascii_case(&ts))
        {
            entry.target_symbols.push(ts);
        }
        if let Some(tf) = target_file
            && !tf.is_empty()
            && !is_ignored_pm_file(&tf)
        {
            if !entry
                .target_files
                .iter()
                .any(|x| x.eq_ignore_ascii_case(&tf))
            {
                entry.target_files.push(tf.clone());
            }
            file_ep_pairs.entry(tf).or_default().insert(low);
        }
    };

    for &(f, t, rk) in &raw_edges {
        if ep_out_rel_ids.contains(&rk)
            && let Some(e) = get_node(f)
            && (e.kind == ep_k || e.kind == entry_k)
            && let Some(s) = scope_nodes.get(&t)
        {
            let tf = resolve_symbol_file_path(&s.file_path, &s.path, prefix, proj_files, proj_file_map);
            let tsym = func_id_to_type
                .get(&s.id.to_ascii_lowercase())
                .cloned()
                .unwrap_or_else(|| s.name.clone());
            register_ep(e, Some(tsym), Some(tf));
        }
        if ep_in_rel_ids.contains(&rk)
            && let Some(s) = scope_nodes.get(&f)
            && let Some(e) = get_node(t)
            && (e.kind == ep_k || e.kind == entry_k)
        {
            let tf = resolve_symbol_file_path(&s.file_path, &s.path, prefix, proj_files, proj_file_map);
            let tsym = func_id_to_type
                .get(&s.id.to_ascii_lowercase())
                .cloned()
                .unwrap_or_else(|| s.name.clone());
            register_ep(e, Some(tsym), Some(tf));
        }
    }
    for n in scope_nodes.values() {
        if n.kind == ep_k || n.kind == entry_k {
            let tf = resolve_symbol_file_path(&n.file_path, &n.path, prefix, proj_files, proj_file_map);
            register_ep(n, None, if tf.is_empty() { None } else { Some(tf) });
        }
    }

    let ep_nodes: Vec<PmEntryPointNode> = ep_order
        .into_iter()
        .filter_map(|k| ep_map.remove(&k))
        .collect();
    let ep_by_file: HashMap<String, usize> = file_ep_pairs
        .into_iter()
        .map(|(k, s)| (k, s.len()))
        .collect();

    Some((
        types,
        functions,
        symbol_edges,
        type_edges,
        resource_links,
        ep_by_file,
        ep_nodes,
    ))
}

fn sql_node_path_matches_prefix(alias: &str) -> String {
    let fp = ce_ontology::node_file_path_sql(alias);
    format!(
        "(({fp} IS NOT NULL AND (substr({fp}, 1, length(@prefix)) = @prefix OR instr({fp}, @slashPrefix) > 0)) \
          OR ({alias}.path IS NOT NULL AND (substr({alias}.path, 1, length(@prefix)) = @prefix OR instr({alias}.path, @slashPrefix) > 0)))"
    )
}

fn load_project_map_files(
    store: &GraphStore,
    project_id: &str,
    project_name: &str,
    project_path: &str,
) -> Vec<PmFile> {
    let proj_k = NodeKind::Project.id();
    let file_k = NodeKind::File.id();
    let contains_r = RelationshipKind::Contains.id();

    let parse_rows = |rows: Vec<Vec<Value>>| -> Vec<PmFile> {
        rows.into_iter()
            .filter_map(|r| {
                let p = val_str(r.first()).replace('\\', "/");
                if p.is_empty() {
                    None
                } else {
                    Some(PmFile {
                        path: p,
                        is_test: val_bool(r.get(1)),
                        line_count: val_i64(r.get(2)),
                    })
                }
            })
            .collect()
    };

    let mut p1 = BTreeMap::new();
    p1.insert("pid".into(), json!(project_id));
    let sql1 = format!(
        "SELECT coalesce(f.path, ''), json_extract(f.properties, '$.is_test'), \
                coalesce(json_extract(f.properties, '$.loc'), json_extract(f.properties, '$.line_count')) \
         FROM nodes p \
         JOIN edges r ON r.from_id = p.nid AND r.kind = {contains_r} \
         JOIN nodes f ON f.nid = r.to_id AND f.kind = {file_k} \
         WHERE p.kind = {proj_k} AND p.id = @pid;"
    );
    if let Ok(res) = store.execute_sql(&sql1, &p1) {
        let files = parse_rows(res.rows);
        if !files.is_empty() {
            return files;
        }
    }

    if !project_name.is_empty() {
        let mut p2 = BTreeMap::new();
        p2.insert("pname".into(), json!(project_name));
        let sql2 = format!(
            "SELECT coalesce(f.path, ''), json_extract(f.properties, '$.is_test'), \
                    coalesce(json_extract(f.properties, '$.loc'), json_extract(f.properties, '$.line_count')) \
             FROM nodes f \
             WHERE f.kind = {file_k} AND json_extract(f.properties, '$.project_name') = @pname;"
        );
        if let Ok(res) = store.execute_sql(&sql2, &p2) {
            let files = parse_rows(res.rows);
            if !files.is_empty() {
                return files;
            }
        }
    }

    let norm = project_path.replace('\\', "/");
    let norm = norm.trim_matches('/');
    if !norm.is_empty() {
        let mut p3 = BTreeMap::new();
        p3.insert("prefix".into(), json!(format!("{norm}/")));
        let sql3 = format!(
            "SELECT coalesce(f.path, ''), json_extract(f.properties, '$.is_test'), \
                    coalesce(json_extract(f.properties, '$.loc'), json_extract(f.properties, '$.line_count')) \
             FROM nodes f \
             WHERE f.kind = {file_k} AND f.path IS NOT NULL AND substr(f.path, 1, length(@prefix)) = @prefix;"
        );
        if let Ok(res) = store.execute_sql(&sql3, &p3) {
            return parse_rows(res.rows);
        }
    }
    Vec::new()
}

fn load_project_map_sub_projects(store: &GraphStore, parent_id: &str) -> Vec<PmSubProject> {
    let proj_k = NodeKind::Project.id();
    let contains_r = RelationshipKind::Contains.id();
    let mut params = BTreeMap::new();
    params.insert("pid".into(), json!(parent_id));
    let mut out = Vec::new();
    let sql = format!(
        "SELECT sub.id, coalesce(sub.name, ''), coalesce(sub.path, '') \
         FROM nodes p \
         JOIN edges r ON r.from_id = p.nid AND r.kind = {contains_r} \
         JOIN nodes sub ON sub.nid = r.to_id AND sub.kind = {proj_k} \
         WHERE p.kind = {proj_k} AND p.id = @pid;"
    );
    if let Ok(res) = store.execute_sql(&sql, &params) {
        for r in res.rows {
            let sid = val_str(r.first());
            if sid.is_empty() {
                continue;
            }
            let sname = val_str(r.get(1));
            let spath = val_str(r.get(2));
            let sfiles = load_project_map_files(store, &sid, &sname, &spath);
            out.push(PmSubProject {
                name: sname,
                files: sfiles,
            });
        }
    }
    out
}

fn query_pm_sql_rows(
    store: &GraphStore,
    sql: &str,
    prefix: &str,
    extra_params: &[(&str, Value)],
    context: &str,
    warnings: &mut Vec<String>,
) -> Vec<Vec<Value>> {
    let mut params = BTreeMap::new();
    let slash_prefix = if prefix.is_empty() {
        String::new()
    } else {
        format!("/{}", prefix.trim_start_matches('/'))
    };
    params.insert("prefix".into(), json!(prefix));
    params.insert("slashPrefix".into(), json!(slash_prefix));
    for (k, v) in extra_params {
        params.insert((*k).to_owned(), v.clone());
    }
    match store.execute_sql(sql, &params) {
        Ok(res) => res.rows,
        Err(e) => {
            warnings.push(format!("{context}: {e}"));
            Vec::new()
        }
    }
}

fn load_types_and_functions(
    store: &GraphStore,
    prefix: &str,
    proj_files: &[String],
    proj_file_map: &HashMap<String, String>,
    warnings: &mut Vec<String>,
) -> (
    Vec<PmTypeNode>,
    Vec<PmFunctionNode>,
    HashMap<String, String>,
) {
    let type_k = NodeKind::Type.id();
    let func_k = NodeKind::Function.id();
    let method_rels = rel_kinds_in_sql(&[
        RelationshipKind::HasMethod,
        RelationshipKind::Defines,
        RelationshipKind::Contains,
        RelationshipKind::HasMember,
    ]);
    let match_t = sql_node_path_matches_prefix("t");
    let match_fn = sql_node_path_matches_prefix("fn");

    let sql_methods = format!(
        "SELECT t.id, coalesce(t.name, ''), fn.id, coalesce(fn.name, ''), \
                coalesce(fn.file_path, fn.path, ''), json_extract(fn.properties, '$.start_line') \
         FROM edges r \
         JOIN nodes t ON t.nid = r.from_id AND t.kind = {type_k} \
         JOIN nodes fn ON fn.nid = r.to_id AND fn.kind = {func_k} \
         WHERE r.kind IN ({method_rels}) AND {match_t};"
    );
    let method_rows = query_pm_sql_rows(store, &sql_methods, prefix, &[], "type methods", warnings);
    let mut type_methods: HashMap<String, Vec<PmMethod>> = HashMap::new();
    let mut func_id_to_type: HashMap<String, String> = HashMap::new();

    for r in method_rows {
        let tid = val_str(r.first());
        let tname = strip_generic_arity(&val_str(r.get(1)));
        let fnid = val_str(r.get(2));
        let fnname = val_str(r.get(3));
        if !tid.is_empty() && !fnname.is_empty() {
            let fn_file =
                resolve_symbol_file_path(&val_str(r.get(4)), "", prefix, proj_files, proj_file_map);
            let fn_line = val_i64(r.get(5));
            type_methods
                .entry(tid.to_ascii_lowercase())
                .or_default()
                .push(PmMethod {
                    name: fnname,
                    file_path: if fn_file.is_empty() {
                        None
                    } else {
                        Some(fn_file)
                    },
                    line: fn_line,
                });
        }
        if !fnid.is_empty() && !tname.is_empty() {
            func_id_to_type.insert(fnid.to_ascii_lowercase(), tname);
        }
    }

    let sql_types = format!(
        "SELECT t.id, coalesce(t.name, ''), \
                coalesce(json_extract(t.properties, '$.sub_kind'), json_extract(t.properties, '$.kind'), json_extract(t.properties, '$.type_kind'), 'Type'), \
                coalesce(t.file_path, t.path, ''), coalesce(t.path, ''), \
                json_extract(t.properties, '$.start_line'), \
                coalesce(json_extract(t.properties, '$.line_count'), json_extract(t.properties, '$.loc')), \
                json_extract(t.properties, '$.is_test') \
         FROM nodes t WHERE t.kind = {type_k} AND {match_t};"
    );
    let type_rows = query_pm_sql_rows(
        store,
        &sql_types,
        prefix,
        &[],
        "project type declarations",
        warnings,
    );
    let mut types = Vec::with_capacity(type_rows.len());
    for r in type_rows {
        let tid = val_str(r.first());
        let t_name = strip_generic_arity(&val_str(r.get(1)));
        let t_file = resolve_symbol_file_path(
            &val_str(r.get(3)),
            &val_str(r.get(4)),
            prefix,
            proj_files,
            proj_file_map,
        );
        if t_name.is_empty() || t_file.is_empty() {
            continue;
        }
        let raw_sk = val_str(r.get(2));
        let sub_kind = canonicalize_type_kind(if raw_sk.is_empty() { "class" } else { &raw_sk });
        let methods = type_methods
            .get(&tid.to_ascii_lowercase())
            .cloned()
            .unwrap_or_default();
        types.push(PmTypeNode {
            name: t_name,
            sub_kind: sub_kind.into(),
            file_path: t_file,
            start_line: val_i64(r.get(5)),
            line_count: val_i64(r.get(6)),
            is_test: val_bool(r.get(7)),
            methods,
        });
    }

    let sql_funcs = format!(
        "SELECT fn.id, coalesce(fn.name, ''), \
                coalesce(fn.file_path, fn.path, ''), coalesce(fn.path, ''), \
                json_extract(fn.properties, '$.start_line'), \
                coalesce(json_extract(fn.properties, '$.line_count'), json_extract(fn.properties, '$.loc')), \
                json_extract(fn.properties, '$.is_test') \
         FROM nodes fn WHERE fn.kind = {func_k} AND {match_fn};"
    );
    let func_rows = query_pm_sql_rows(
        store,
        &sql_funcs,
        prefix,
        &[],
        "project function declarations",
        warnings,
    );
    let mut functions = Vec::with_capacity(func_rows.len());
    for r in func_rows {
        let fn_id = val_str(r.first());
        let fn_name = val_str(r.get(1));
        let fn_file = resolve_symbol_file_path(
            &val_str(r.get(2)),
            &val_str(r.get(3)),
            prefix,
            proj_files,
            proj_file_map,
        );
        if fn_name.is_empty() || fn_file.is_empty() {
            continue;
        }
        let enc_type = func_id_to_type.get(&fn_id.to_ascii_lowercase()).cloned();
        functions.push(PmFunctionNode {
            name: fn_name,
            file_path: fn_file,
            start_line: val_i64(r.get(4)),
            line_count: val_i64(r.get(5)),
            is_test: val_bool(r.get(6)),
            enclosing_type_name: enc_type.filter(|s| !s.is_empty()),
        });
    }

    (types, functions, func_id_to_type)
}

#[allow(clippy::too_many_arguments)]
fn load_symbol_and_type_edges(
    store: &GraphStore,
    prefix: &str,
    sel: &ProjectInfo,
    all_projects: &[ProjectInfo],
    sub_projects: &[PmSubProject],
    proj_files: &[String],
    proj_file_map: &HashMap<String, String>,
    func_id_to_type: &HashMap<String, String>,
    warnings: &mut Vec<String>,
) -> (Vec<PmSymbolEdge>, Vec<PmTypeEdge>, Vec<PmResourceLink>) {
    let lifted_sql = rel_kinds_in_sql(LIFTED_REL_KINDS);
    let match_a = sql_node_path_matches_prefix("a");
    let match_b = sql_node_path_matches_prefix("b");
    let sql_edges = format!(
        "SELECT a.id, b.id, coalesce(a.file_path, a.path, ''), coalesce(a.path, ''), \
                coalesce(b.file_path, b.path, ''), coalesce(b.path, ''), r.kind, \
                coalesce(a.name, ''), coalesce(b.name, ''), json_extract(a.properties, '$.start_line') \
         FROM edges r \
         JOIN nodes a ON a.nid = r.from_id \
         JOIN nodes b ON b.nid = r.to_id \
         WHERE r.kind IN ({lifted_sql}) AND {match_a} AND {match_b} \
         LIMIT {EDGE_ROW_LIMIT};"
    );
    let rows = query_pm_sql_rows(store, &sql_edges, prefix, &[], "symbol edges", warnings);
    if rows.len() >= EDGE_ROW_LIMIT {
        warnings.push(format!(
            "Symbol edges truncated at {EDGE_ROW_LIMIT} rows."
        ));
    }

    let mut symbol_edges = Vec::with_capacity(rows.len());
    let mut type_edges = Vec::with_capacity(rows.len());

    for r in rows {
        let from_file = resolve_symbol_file_path(
            &val_str(r.get(2)),
            &val_str(r.get(3)),
            prefix,
            proj_files,
            proj_file_map,
        );
        let to_file = resolve_symbol_file_path(
            &val_str(r.get(4)),
            &val_str(r.get(5)),
            prefix,
            proj_files,
            proj_file_map,
        );
        if from_file.is_empty() || to_file.is_empty() {
            continue;
        }
        let from_id = val_str(r.first()).to_ascii_lowercase();
        let to_id = val_str(r.get(1)).to_ascii_lowercase();
        let from_sym = func_id_to_type
            .get(&from_id)
            .cloned()
            .unwrap_or_else(|| val_str(r.get(7)));
        let to_sym = func_id_to_type
            .get(&to_id)
            .cloned()
            .unwrap_or_else(|| val_str(r.get(8)));
        let kind = val_i64(r.get(6))
            .and_then(|k| decode_rel_kind(k as i32))
            .unwrap_or("CALLS")
            .to_owned();
        let line = val_i64(r.get(9));

        if !from_file.eq_ignore_ascii_case(&to_file) {
            symbol_edges.push(PmSymbolEdge {
                from_file: from_file.clone(),
                to_file: to_file.clone(),
                kind: kind.clone(),
                from_symbol: Some(from_sym.clone()),
                to_symbol: Some(to_sym.clone()),
                from_line: line,
            });
        }
        if !from_sym.eq_ignore_ascii_case(&to_sym) || !from_file.eq_ignore_ascii_case(&to_file) {
            type_edges.push(PmTypeEdge {
                from_symbol: from_sym,
                from_file,
                to_symbol: to_sym,
                to_file,
                kind,
                line,
                is_external_caller: false,
            });
        }
    }

    // Synthesize USES_TYPE edges from `Type -[:HAS_MEMBER]-> Member` `data_type`
    let type_k = NodeKind::Type.id();
    let member_k = NodeKind::Member.id();
    let has_member_r = RelationshipKind::HasMember.id();
    let match_t = sql_node_path_matches_prefix("t");
    let sql_tmap = format!(
        "SELECT coalesce(t.name, ''), coalesce(t.file_path, t.path, ''), coalesce(t.path, '') \
         FROM nodes t WHERE t.kind = {type_k} AND {match_t};"
    );
    let t_rows = query_pm_sql_rows(store, &sql_tmap, prefix, &[], "project types", warnings);
    let mut type_to_files: HashMap<String, Vec<String>> = HashMap::new();
    for r in t_rows {
        let t_name = strip_generic_arity(&val_str(r.first()));
        let t_file = resolve_symbol_file_path(
            &val_str(r.get(1)),
            &val_str(r.get(2)),
            prefix,
            proj_files,
            proj_file_map,
        );
        if t_name.is_empty() || t_file.is_empty() {
            continue;
        }
        let list = type_to_files.entry(t_name).or_default();
        if !list.iter().any(|f| f.eq_ignore_ascii_case(&t_file)) {
            list.push(t_file);
        }
    }

    if !type_to_files.is_empty() {
        let sql_members = format!(
            "SELECT coalesce(t.name, ''), coalesce(t.file_path, t.path, ''), coalesce(t.path, ''), \
                    coalesce(json_extract(m.properties, '$.data_type'), ''), \
                    json_extract(m.properties, '$.start_line') \
             FROM edges r \
             JOIN nodes t ON t.nid = r.from_id AND t.kind = {type_k} \
             JOIN nodes m ON m.nid = r.to_id AND m.kind = {member_k} \
             WHERE r.kind = {has_member_r} AND {match_t} \
               AND coalesce(json_extract(m.properties, '$.data_type'), '') <> '';"
        );
        let m_rows = query_pm_sql_rows(
            store,
            &sql_members,
            prefix,
            &[],
            "member type references",
            warnings,
        );
        let mut seen_member_edges: HashSet<(String, String, String, String)> = HashSet::new();
        for r in m_rows {
            let from_name = strip_generic_arity(&val_str(r.first()));
            let from_file = resolve_symbol_file_path(
                &val_str(r.get(1)),
                &val_str(r.get(2)),
                prefix,
                proj_files,
                proj_file_map,
            );
            let dtype = val_str(r.get(3));
            let line = val_i64(r.get(4));
            if from_file.is_empty() || dtype.is_empty() {
                continue;
            }
            for tok in extract_type_identifiers(&dtype) {
                let Some(target_files) = type_to_files.get(&tok) else {
                    continue;
                };
                for to_file in target_files {
                    if seen_member_edges.insert((
                        from_file.clone(),
                        to_file.clone(),
                        from_name.clone(),
                        tok.clone(),
                    )) {
                        if !from_file.eq_ignore_ascii_case(to_file) {
                            symbol_edges.push(PmSymbolEdge {
                                from_file: from_file.clone(),
                                to_file: to_file.clone(),
                                kind: "USES_TYPE".into(),
                                from_symbol: Some(from_name.clone()),
                                to_symbol: Some(tok.clone()),
                                from_line: line,
                            });
                        }
                        if !from_name.eq_ignore_ascii_case(&tok) {
                            type_edges.push(PmTypeEdge {
                                from_symbol: from_name.clone(),
                                from_file: from_file.clone(),
                                to_symbol: tok.clone(),
                                to_file: to_file.clone(),
                                kind: "USES_TYPE".into(),
                                line,
                                is_external_caller: false,
                            });
                        }
                    }
                }
            }
        }
    }

    let mut lib_links: Vec<PmResourceLink> = Vec::new();
    let sub_names: HashSet<String> = sub_projects
        .iter()
        .map(|s| s.name.to_ascii_lowercase())
        .collect();
    let mut non_test_by_name: HashMap<String, &ProjectInfo> = HashMap::new();
    for p in all_projects {
        if !p.is_test
            && !p.name.is_empty()
            && !sub_names.contains(&p.name.to_ascii_lowercase())
        {
            non_test_by_name
                .entry(p.name.to_ascii_lowercase())
                .or_insert(p);
        }
    }

    if !sel.name.is_empty() {
        let extra = [("projName", json!(&sel.name))];
        let src_test_filter = if sel.is_test {
            ""
        } else {
            " AND coalesce(CAST(json_extract(a.properties, '$.is_test') AS TEXT), '') NOT IN ('1', 'true')"
        };
        let sql_cross_out = format!(
            "SELECT a.id, coalesce(a.name, ''), coalesce(a.file_path, a.path, ''), coalesce(a.path, ''), \
                    json_extract(a.properties, '$.start_line'), r.kind, \
                    coalesce(json_extract(b.properties, '$.project_name'), '') \
             FROM edges r \
             JOIN nodes a ON a.nid = r.from_id \
             JOIN nodes b ON b.nid = r.to_id \
             WHERE r.kind IN ({lifted_sql}) AND {match_a} \
               AND coalesce(json_extract(b.properties, '$.project_name'), '') <> '' \
               AND json_extract(b.properties, '$.project_name') <> @projName{src_test_filter} \
               AND coalesce(CAST(json_extract(b.properties, '$.is_test') AS TEXT), '') NOT IN ('1', 'true') \
             LIMIT 50000;"
        );
        for cr in query_pm_sql_rows(
            store,
            &sql_cross_out,
            prefix,
            &extra,
            "cross-project outbound calls",
            warnings,
        ) {
            let t_proj_name = val_str(cr.get(6));
            let Some(&t_proj) = non_test_by_name.get(&t_proj_name.to_ascii_lowercase()) else {
                continue;
            };
            let from_file = resolve_symbol_file_path(
                &val_str(cr.get(2)),
                &val_str(cr.get(3)),
                prefix,
                proj_files,
                proj_file_map,
            );
            if from_file.is_empty() || is_ignored_pm_file(&from_file) {
                continue;
            }
            let from_id = val_str(cr.first()).to_ascii_lowercase();
            let from_sym = func_id_to_type
                .get(&from_id)
                .cloned()
                .unwrap_or_else(|| val_str(cr.get(1)));
            let rk = val_i64(cr.get(5))
                .and_then(|k| decode_rel_kind(k as i32))
                .unwrap_or("CALLS")
                .to_owned();
            lib_links.push(PmResourceLink {
                file: from_file,
                resource_id: t_proj.id.clone(),
                resource_kind: "Library".into(),
                resource_name: t_proj.name.clone(),
                kind: rk,
                symbol: Some(from_sym),
                line: val_i64(cr.get(4)),
            });
        }

        let sql_cross_in = format!(
            "SELECT b.id, coalesce(b.name, ''), coalesce(b.file_path, b.path, ''), coalesce(b.path, '') \
             FROM edges r \
             JOIN nodes a ON a.nid = r.from_id \
             JOIN nodes b ON b.nid = r.to_id \
             WHERE r.kind IN ({lifted_sql}) AND {match_b} \
               AND coalesce(json_extract(a.properties, '$.project_name'), '') <> '' \
               AND json_extract(a.properties, '$.project_name') <> @projName \
               AND coalesce(CAST(json_extract(a.properties, '$.is_test') AS TEXT), '') NOT IN ('1', 'true') \
             LIMIT 50000;"
        );
        for cr in query_pm_sql_rows(
            store,
            &sql_cross_in,
            prefix,
            &extra,
            "cross-project inbound calls",
            warnings,
        ) {
            let to_file = resolve_symbol_file_path(
                &val_str(cr.get(2)),
                &val_str(cr.get(3)),
                prefix,
                proj_files,
                proj_file_map,
            );
            let to_id = val_str(cr.first()).to_ascii_lowercase();
            let to_sym = func_id_to_type
                .get(&to_id)
                .cloned()
                .unwrap_or_else(|| val_str(cr.get(1)));
            if to_sym.is_empty() && to_file.is_empty() {
                continue;
            }
            type_edges.push(PmTypeEdge {
                from_symbol: String::new(),
                from_file: String::new(),
                to_symbol: to_sym,
                to_file,
                kind: "CALLS".into(),
                line: None,
                is_external_caller: true,
            });
        }
    }

    (symbol_edges, type_edges, lib_links)
}

fn load_resource_links(
    store: &GraphStore,
    prefix: &str,
    proj_files: &[String],
    proj_file_map: &HashMap<String, String>,
    func_id_to_type: &HashMap<String, String>,
    warnings: &mut Vec<String>,
) -> Vec<PmResourceLink> {
    let res_kinds_sql = node_kinds_in_sql(RESOURCE_NODE_KINDS);
    let excl_s_sql = node_kinds_in_sql(&[NodeKind::Project, NodeKind::Database, NodeKind::Domain]);
    let acc_rels_sql = rel_kinds_in_sql(&[
        RelationshipKind::AccessedBy,
        RelationshipKind::TransitivelyCalls,
    ]);
    let tbl_k = NodeKind::Table.id();
    let qry_k = NodeKind::Query.id();
    let file_k = NodeKind::File.id();
    let contains_r = RelationshipKind::Contains.id();
    let defines_r = RelationshipKind::Defines.id();
    let match_s = sql_node_path_matches_prefix("s");
    let match_f = sql_node_path_matches_prefix("f");
    let proj_cols = "SELECT res.id, res.kind, coalesce(res.name, ''), r.kind, coalesce(s.file_path, s.path, ''), coalesce(s.path, ''), s.id, coalesce(s.name, ''), json_extract(s.properties, '$.start_line')";

    let queries = [
        (
            format!(
                "{proj_cols} FROM edges r \
                 JOIN nodes res ON res.nid = r.from_id \
                 JOIN nodes s ON s.nid = r.to_id \
                 WHERE res.kind IN ({res_kinds_sql}) AND s.kind NOT IN ({excl_s_sql}) AND {match_s};"
            ),
            "resource links (inbound)",
        ),
        (
            format!(
                "{proj_cols} FROM edges r \
                 JOIN nodes s ON s.nid = r.from_id \
                 JOIN nodes res ON res.nid = r.to_id \
                 WHERE res.kind IN ({res_kinds_sql}) AND s.kind NOT IN ({excl_s_sql}) AND {match_s};"
            ),
            "resource links (outbound)",
        ),
        (
            format!(
                "{proj_cols} FROM edges r \
                 JOIN nodes q ON q.nid = r.from_id AND q.kind = {qry_k} \
                 JOIN nodes res ON res.nid = r.to_id AND res.kind = {tbl_k} \
                 JOIN edges a ON a.from_id = q.nid AND a.kind IN ({acc_rels_sql}) \
                 JOIN nodes s ON s.nid = a.to_id \
                 WHERE {match_s};"
            ),
            "query tables (accessed by)",
        ),
        (
            format!(
                "{proj_cols} FROM edges a \
                 JOIN nodes s ON s.nid = a.from_id \
                 JOIN nodes q ON q.nid = a.to_id AND q.kind = {qry_k} \
                 JOIN edges r ON r.from_id = q.nid \
                 JOIN nodes res ON res.nid = r.to_id AND res.kind = {tbl_k} \
                 WHERE {match_s};"
            ),
            "query tables (declared)",
        ),
        (
            format!(
                "SELECT res.id, {tbl_k}, coalesce(res.name, ''), {defines_r}, \
                        coalesce(f.file_path, f.path, ''), coalesce(f.path, ''), res.id, coalesce(res.name, ''), 1 \
                 FROM edges r1 \
                 JOIN nodes f ON f.nid = r1.from_id AND f.kind = {file_k} \
                 JOIN nodes res ON res.nid = r1.to_id AND res.kind = {tbl_k} \
                 WHERE r1.kind = {contains_r} AND {match_f} \
                 UNION ALL \
                 SELECT res.id, {tbl_k}, coalesce(res.name, ''), {defines_r}, \
                        coalesce(f.file_path, f.path, ''), coalesce(f.path, ''), res.id, coalesce(res.name, ''), 1 \
                 FROM edges r1 \
                 JOIN nodes f ON f.nid = r1.from_id AND f.kind = {file_k} \
                 JOIN edges r2 ON r2.from_id = r1.to_id AND r2.kind = {contains_r} \
                 JOIN nodes res ON res.nid = r2.to_id AND res.kind = {tbl_k} \
                 WHERE r1.kind = {contains_r} AND {match_f};"
            ),
            "ddl schema tables",
        ),
    ];

    let mut links = Vec::new();
    for (sql, ctx_label) in &queries {
        for r in query_pm_sql_rows(store, sql, prefix, &[], ctx_label, warnings) {
            let norm_file = resolve_symbol_file_path(
                &val_str(r.get(4)),
                &val_str(r.get(5)),
                prefix,
                proj_files,
                proj_file_map,
            );
            if norm_file.is_empty() || is_ignored_pm_file(&norm_file) {
                continue;
            }
            let res_id = val_str(r.first());
            let rk = val_i64(r.get(1))
                .and_then(|k| decode_node_kind(k as i32))
                .unwrap_or("Table")
                .to_owned();
            let rname = val_str(r.get(2));
            let rel_k = val_i64(r.get(3))
                .and_then(|k| decode_rel_kind(k as i32))
                .unwrap_or("RELATED")
                .to_owned();
            let sid = val_str(r.get(6)).to_ascii_lowercase();
            let sym = func_id_to_type
                .get(&sid)
                .cloned()
                .unwrap_or_else(|| val_str(r.get(7)));
            links.push(PmResourceLink {
                file: norm_file,
                resource_id: res_id.clone(),
                resource_kind: rk,
                resource_name: if rname.is_empty() { res_id } else { rname },
                kind: rel_k,
                symbol: if sym.is_empty() { None } else { Some(sym) },
                line: val_i64(r.get(8)),
            });
        }
    }
    links
}

fn load_entry_points(
    store: &GraphStore,
    prefix: &str,
    proj_files: &[String],
    proj_file_map: &HashMap<String, String>,
    func_id_to_type: &HashMap<String, String>,
    warnings: &mut Vec<String>,
) -> (HashMap<String, usize>, Vec<PmEntryPointNode>) {
    let ep_kinds_sql = node_kinds_in_sql(&[NodeKind::Endpoint, NodeKind::EntryPoint]);
    let out_rels_sql = rel_kinds_in_sql(&[
        RelationshipKind::Triggers,
        RelationshipKind::ExposedBy,
        RelationshipKind::Calls,
        RelationshipKind::ImplementedBy,
    ]);
    let in_rels_sql = rel_kinds_in_sql(&[RelationshipKind::Implements, RelationshipKind::Exposes]);
    let match_s = sql_node_path_matches_prefix("s");
    let match_e = sql_node_path_matches_prefix("e");
    let sub_kind_expr = "coalesce(json_extract(e.properties, '$.protocol'), json_extract(e.properties, '$.entry_type'), json_extract(e.properties, '$.http_method'), '')";

    let sql_out = format!(
        "SELECT e.id, coalesce(e.name, ''), e.kind, {sub_kind_expr}, \
                coalesce(e.file_path, e.path, ''), json_extract(e.properties, '$.start_line'), \
                s.id, coalesce(s.name, ''), coalesce(s.file_path, s.path, ''), coalesce(s.path, '') \
         FROM edges r \
         JOIN nodes e ON e.nid = r.from_id AND e.kind IN ({ep_kinds_sql}) \
         JOIN nodes s ON s.nid = r.to_id \
         WHERE r.kind IN ({out_rels_sql}) AND {match_s};"
    );
    let sql_in = format!(
        "SELECT e.id, coalesce(e.name, ''), e.kind, {sub_kind_expr}, \
                coalesce(e.file_path, e.path, ''), json_extract(e.properties, '$.start_line'), \
                s.id, coalesce(s.name, ''), coalesce(s.file_path, s.path, ''), coalesce(s.path, '') \
         FROM edges r \
         JOIN nodes s ON s.nid = r.from_id \
         JOIN nodes e ON e.nid = r.to_id AND e.kind IN ({ep_kinds_sql}) \
         WHERE r.kind IN ({in_rels_sql}) AND {match_s};"
    );
    let sql_dir = format!(
        "SELECT e.id, coalesce(e.name, ''), e.kind, {sub_kind_expr}, \
                coalesce(e.file_path, e.path, ''), coalesce(e.path, ''), \
                json_extract(e.properties, '$.start_line') \
         FROM nodes e \
         WHERE e.kind IN ({ep_kinds_sql}) AND {match_e};"
    );

    let out_rows = query_pm_sql_rows(
        store,
        &sql_out,
        prefix,
        &[],
        "entry points (outbound edges)",
        warnings,
    );
    let in_rows = query_pm_sql_rows(
        store,
        &sql_in,
        prefix,
        &[],
        "entry points (inbound edges)",
        warnings,
    );
    let dir_rows = query_pm_sql_rows(
        store,
        &sql_dir,
        prefix,
        &[],
        "entry points (direct)",
        warnings,
    );

    let mut ep_order: Vec<String> = Vec::new();
    let mut ep_map: HashMap<String, PmEntryPointNode> = HashMap::new();
    let mut file_ep_pairs: HashMap<String, HashSet<String>> = HashMap::new();

    let mut register = |eid: String,
                        ename: String,
                        ekind: String,
                        sub_kind: String,
                        ep_file: String,
                        line: Option<i64>,
                        target_sym: Option<String>,
                        target_file: Option<String>| {
        if eid.is_empty() {
            return;
        }
        let low = eid.to_ascii_lowercase();
        let entry = ep_map.entry(low.clone()).or_insert_with(|| {
            ep_order.push(low.clone());
            let parsed_sk = if sub_kind.trim().is_empty() {
                None
            } else {
                Some(canonicalize_entry_point_type(&sub_kind).to_owned())
            };
            PmEntryPointNode {
                id: eid.clone(),
                name: if ename.is_empty() { eid } else { ename },
                kind: if ekind.is_empty() {
                    "EntryPoint".into()
                } else {
                    ekind
                },
                file_path: ep_file,
                line,
                sub_kind: parsed_sk,
                target_symbols: Vec::new(),
                target_files: Vec::new(),
            }
        });
        if let Some(ts) = target_sym
            && !ts.is_empty()
        {
            entry.target_symbols.push(ts);
        }
        if let Some(tf) = target_file
            && !tf.is_empty()
        {
            entry.target_files.push(tf.clone());
            file_ep_pairs
                .entry(tf.to_ascii_lowercase())
                .or_default()
                .insert(low);
        }
    };

    for r in out_rows.into_iter().chain(in_rows) {
        let eid = val_str(r.first());
        let s_file = resolve_symbol_file_path(
            &val_str(r.get(8)),
            &val_str(r.get(9)),
            prefix,
            proj_files,
            proj_file_map,
        );
        let e_file =
            resolve_symbol_file_path(&val_str(r.get(4)), "", prefix, proj_files, proj_file_map);
        let sid = val_str(r.get(6)).to_ascii_lowercase();
        let target_sym = func_id_to_type
            .get(&sid)
            .cloned()
            .unwrap_or_else(|| strip_generic_arity(&val_str(r.get(7))));
        let ek = val_i64(r.get(2))
            .and_then(|k| decode_node_kind(k as i32))
            .unwrap_or("Endpoint")
            .to_owned();
        register(
            eid,
            val_str(r.get(1)),
            ek,
            val_str(r.get(3)),
            if !e_file.is_empty() {
                e_file
            } else {
                s_file.clone()
            },
            val_i64(r.get(5)),
            Some(target_sym),
            Some(s_file),
        );
    }

    for r in dir_rows {
        let eid = val_str(r.first());
        let e_file = resolve_symbol_file_path(
            &val_str(r.get(4)),
            &val_str(r.get(5)),
            prefix,
            proj_files,
            proj_file_map,
        );
        let ek = val_i64(r.get(2))
            .and_then(|k| decode_node_kind(k as i32))
            .unwrap_or("EntryPoint")
            .to_owned();
        register(
            eid,
            val_str(r.get(1)),
            ek,
            val_str(r.get(3)),
            e_file.clone(),
            val_i64(r.get(6)),
            None,
            Some(e_file),
        );
    }

    let by_file: HashMap<String, usize> = file_ep_pairs
        .into_iter()
        .map(|(f, set)| (f, set.len()))
        .collect();
    let nodes: Vec<PmEntryPointNode> = ep_order
        .into_iter()
        .filter_map(|k| ep_map.remove(&k))
        .collect();
    (by_file, nodes)
}

#[allow(clippy::too_many_arguments)]
fn build_project_map_result(
    sel: &ProjectInfo,
    excluded_subpaths: &[String],
    sub_projects: &[PmSubProject],
    files: &[PmFile],
    symbol_edges: &[PmSymbolEdge],
    resource_links: &[PmResourceLink],
    ep_by_file: &HashMap<String, usize>,
    ep_nodes: &[PmEntryPointNode],
    types: &[PmTypeNode],
    functions: &[PmFunctionNode],
    type_edges: &[PmTypeEdge],
) -> PmResult {
    let mut source_files: Vec<PmFile> = files
        .iter()
        .filter(|f| !f.is_test && !is_ignored_pm_file(&f.path))
        .cloned()
        .collect();

    if !excluded_subpaths.is_empty() {
        let norm_proj = sel.path.replace('\\', "/");
        let norm_proj = norm_proj.trim_matches('/');
        let prefixes: Vec<String> = excluded_subpaths
            .iter()
            .map(|ex| {
                let ex_c = ex.replace('\\', "/");
                let ex_c = ex_c.trim_matches('/');
                if norm_proj.is_empty() {
                    format!("{ex_c}/").to_ascii_lowercase()
                } else {
                    format!("{norm_proj}/{ex_c}/").to_ascii_lowercase()
                }
            })
            .collect();
        source_files.retain(|f| {
            let norm = f
                .path
                .replace('\\', "/")
                .trim_start_matches('/')
                .to_ascii_lowercase();
            !prefixes.iter().any(|pre| norm.starts_with(pre))
        });
    }

    if sel.is_build_orchestrator || !sub_projects.is_empty() {
        let non_build: Vec<PmFile> = source_files
            .iter()
            .filter(|f| !is_build_tool_script(&f.path))
            .cloned()
            .collect();
        if !non_build.is_empty() || !sub_projects.is_empty() {
            source_files = non_build;
        }
    }

    if source_files.is_empty() && sub_projects.is_empty() {
        source_files = files.iter().filter(|f| !f.is_test).cloned().collect();
    }

    let is_pure_orch = !sub_projects.is_empty() && source_files.is_empty();
    if !is_pure_orch && (!types.is_empty() || !functions.is_empty())
        && let Some(class_res) = try_build_class_map(
            sel,
            files,
            &source_files,
            symbol_edges,
            resource_links,
            ep_by_file,
            ep_nodes,
            types,
            functions,
            type_edges,
        )
        && !class_res.modules.is_empty()
    {
        return class_res;
    }

    let test_excluded = files.len() - files.iter().filter(|f| !f.is_test).count();
    build_folder_or_file_project_map(
        sel,
        sub_projects,
        &source_files,
        symbol_edges,
        resource_links,
        ep_by_file,
        ep_nodes,
        test_excluded,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_folder_or_file_project_map(
    sel: &ProjectInfo,
    sub_projects: &[PmSubProject],
    source_files: &[PmFile],
    symbol_edges: &[PmSymbolEdge],
    resource_links: &[PmResourceLink],
    ep_by_file: &HashMap<String, usize>,
    ep_nodes: &[PmEntryPointNode],
    test_excluded: usize,
) -> PmResult {
    let mut proj_root = sel.path.replace('\\', "/").trim_matches('/').to_owned();
    if proj_root == "." {
        proj_root.clear();
    }

    let is_pure_orch = !sub_projects.is_empty() && source_files.is_empty();

    struct ModBucket {
        id: String,
        name: String,
        path: String,
        node_kind_override: Option<String>,
        pm_type: Option<String>,
        is_root_files: bool,
        is_sub_project: bool,
        sub_project_id: Option<String>,
        sub_project_kind: Option<String>,
        files: Vec<String>,
        files_low: HashSet<String>,
        line_count: i64,
        entry_point_count: usize,
        resource_links_count: usize,
        touches_data_res: bool,
        data_file_set: HashSet<String>,
    }

    let strip_proj_root = |fp: &str| -> String {
        let norm = fp.replace('\\', "/").trim_start_matches('/').to_owned();
        if proj_root.is_empty() {
            return norm;
        }
        let pref = format!("{}/", proj_root.to_ascii_lowercase());
        if norm.to_ascii_lowercase().starts_with(&pref) {
            norm[pref.len()..].to_owned()
        } else {
            norm
        }
    };

    let mut source_root = proj_root.clone();
    let granularity: &'static str;
    let mut buckets_order: Vec<String> = Vec::new();
    let mut buckets: HashMap<String, ModBucket> = HashMap::new();
    let mut file_to_mod: HashMap<String, String> = HashMap::new();

    if is_pure_orch {
        granularity = "module";
        for sp in sub_projects {
            let mod_id = format!("pm:sp:{}", sp.name);
            let low_id = mod_id.to_ascii_lowercase();
            let mut b = ModBucket {
                id: mod_id.clone(),
                name: sp.name.clone(),
                path: sp.name.clone(),
                node_kind_override: Some("Project".into()),
                pm_type: Some("subproject".into()),
                is_root_files: false,
                is_sub_project: true,
                sub_project_id: Some(format!("workspace:p:{}", sp.name)),
                sub_project_kind: Some("Project".into()),
                files: Vec::new(),
                files_low: HashSet::new(),
                line_count: 0,
                entry_point_count: 0,
                resource_links_count: 0,
                touches_data_res: false,
                data_file_set: HashSet::new(),
            };
            for f in &sp.files {
                let flow = f.path.replace('\\', "/").to_ascii_lowercase();
                if b.files_low.insert(flow.clone()) {
                    b.files.push(f.path.clone());
                    b.line_count += f.line_count.unwrap_or(0);
                    file_to_mod.insert(flow, mod_id.clone());
                }
            }
            buckets_order.push(low_id.clone());
            buckets.insert(low_id, b);
        }
    } else {
        // Compute relative paths under proj_root and auto-drill common single container (`src/`, `app/`, `lib/`).
        let mut rels: Vec<(String, &PmFile)> = source_files
            .iter()
            .map(|f| (strip_proj_root(&f.path), f))
            .collect();

        loop {
            let mut first_dirs: HashSet<String> = HashSet::new();
            let mut has_root_file = false;
            for (rel, _) in &rels {
                if let Some((dir, _)) = rel.split_once('/') {
                    first_dirs.insert(dir.to_ascii_lowercase());
                } else {
                    has_root_file = true;
                }
            }
            if !has_root_file && first_dirs.len() == 1 {
                let only_dir = rels
                    .first()
                    .and_then(|(r, _)| r.split_once('/').map(|(d, _)| d.to_owned()))
                    .unwrap_or_default();
                let has_nested = rels
                    .iter()
                    .any(|(r, _)| r.split_once('/').is_some_and(|(_, rest)| rest.contains('/')));
                if !only_dir.is_empty() && has_nested {
                    source_root = if source_root.is_empty() {
                        only_dir.clone()
                    } else {
                        format!("{source_root}/{only_dir}")
                    };
                    let drop_len = only_dir.len() + 1;
                    for (r, _) in &mut rels {
                        if r.len() > drop_len {
                            *r = r[drop_len..].to_owned();
                        }
                    }
                    continue;
                }
            }
            break;
        }

        let all_flat = !rels.is_empty() && rels.iter().all(|(r, _)| !r.contains('/'));
        if all_flat {
            granularity = "file";
            for (rel, f) in &rels {
                let mod_id = format!("pm:file:{rel}");
                let low_id = mod_id.to_ascii_lowercase();
                let flow = f.path.replace('\\', "/").to_ascii_lowercase();
                file_to_mod.insert(flow.clone(), mod_id.clone());
                let mut files_low = HashSet::new();
                files_low.insert(flow);
                buckets.entry(low_id.clone()).or_insert_with(|| {
                    buckets_order.push(low_id);
                    ModBucket {
                        id: mod_id,
                        name: rel.clone(),
                        path: f.path.clone(),
                        node_kind_override: Some("File".into()),
                        pm_type: Some("file".into()),
                        is_root_files: true,
                        is_sub_project: false,
                        sub_project_id: None,
                        sub_project_kind: None,
                        files: vec![f.path.clone()],
                        files_low,
                        line_count: f.line_count.unwrap_or(1),
                        entry_point_count: 0,
                        resource_links_count: 0,
                        touches_data_res: false,
                        data_file_set: HashSet::new(),
                    }
                });
            }
        } else {
            granularity = "module";
            for (rel, f) in &rels {
                let (folder_key, is_root) = match rel.split_once('/') {
                    Some((dir, _)) if !dir.is_empty() => (dir.to_owned(), false),
                    _ => ("(root)".to_owned(), true),
                };
                let mod_id = format!("pm:mod:{folder_key}");
                let low_id = mod_id.to_ascii_lowercase();
                let mod_path = if is_root {
                    source_root.clone()
                } else if source_root.is_empty() {
                    folder_key.clone()
                } else {
                    format!("{source_root}/{folder_key}")
                };
                let b = buckets.entry(low_id.clone()).or_insert_with(|| {
                    buckets_order.push(low_id.clone());
                    ModBucket {
                        id: mod_id.clone(),
                        name: folder_key.clone(),
                        path: mod_path,
                        node_kind_override: None,
                        pm_type: Some("module".into()),
                        is_root_files: is_root,
                        is_sub_project: false,
                        sub_project_id: None,
                        sub_project_kind: None,
                        files: Vec::new(),
                        files_low: HashSet::new(),
                        line_count: 0,
                        entry_point_count: 0,
                        resource_links_count: 0,
                        touches_data_res: false,
                        data_file_set: HashSet::new(),
                    }
                });
                let flow = f.path.replace('\\', "/").to_ascii_lowercase();
                if b.files_low.insert(flow.clone()) {
                    b.files.push(f.path.clone());
                    b.line_count += f.line_count.unwrap_or(0);
                    file_to_mod.insert(flow, mod_id.clone());
                }
            }
        }
    }

    // Pre-index all slash-delimited suffixes of known module files so lookups stay O(path_depth)
    // instead of scanning every file in `file_to_mod` per edge.
    let mut suffix_to_mod: HashMap<&str, &str> = HashMap::new();
    for (k, m) in &file_to_mod {
        let mut rest = k.as_str();
        while let Some((_, tail)) = rest.split_once('/') {
            if !tail.is_empty() {
                suffix_to_mod.entry(tail).or_insert(m.as_str());
            }
            rest = tail;
        }
    }

    let resolve_file_to_mod = |raw_fp: &str| -> Option<String> {
        let low = raw_fp
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_ascii_lowercase();
        if low.is_empty() {
            return None;
        }
        if let Some(m) = file_to_mod.get(&low) {
            return Some(m.clone());
        }
        if let Some(&m) = suffix_to_mod.get(low.as_str()) {
            return Some(m.to_owned());
        }
        let mut rest = low.as_str();
        while let Some((_, tail)) = rest.split_once('/') {
            if let Some(m) = file_to_mod.get(tail) {
                return Some(m.clone());
            }
            rest = tail;
        }
        None
    };

    // Apply entry points
    for (fp_low, cnt) in ep_by_file {
        if let Some(mod_id) = resolve_file_to_mod(fp_low)
            && let Some(b) = buckets.get_mut(&mod_id.to_ascii_lowercase())
        {
            b.entry_point_count += *cnt;
        }
    }
    for ep in ep_nodes {
        let mut applied = false;
        if !ep.file_path.is_empty()
            && let Some(mod_id) = resolve_file_to_mod(&ep.file_path)
            && let Some(b) = buckets.get_mut(&mod_id.to_ascii_lowercase())
        {
            if b.entry_point_count == 0 {
                b.entry_point_count = 1;
            }
            applied = true;
        }
        if !applied {
            for tf in &ep.target_files {
                if let Some(mod_id) = resolve_file_to_mod(tf)
                    && let Some(b) = buckets.get_mut(&mod_id.to_ascii_lowercase())
                    && b.entry_point_count == 0
                {
                    b.entry_point_count = 1;
                }
            }
        }
    }

    // Lift symbol edges between modules
    let mut edge_order: Vec<(String, String)> = Vec::new();
    let mut edge_map: HashMap<(String, String), PmEdge> = HashMap::new();
    let mut fan_in_sets: HashMap<String, HashSet<String>> = HashMap::new();
    let mut fan_out_sets: HashMap<String, HashSet<String>> = HashMap::new();

    for se in symbol_edges {
        let Some(src_mod) = resolve_file_to_mod(&se.from_file) else {
            continue;
        };
        let Some(dst_mod) = resolve_file_to_mod(&se.to_file) else {
            continue;
        };
        let src_low = src_mod.to_ascii_lowercase();
        let dst_low = dst_mod.to_ascii_lowercase();
        if src_low == dst_low {
            continue;
        }
        fan_out_sets
            .entry(src_low.clone())
            .or_default()
            .insert(dst_low.clone());
        fan_in_sets
            .entry(dst_low.clone())
            .or_default()
            .insert(src_low.clone());

        let key = (src_low, dst_low);
        let edge = edge_map.entry(key.clone()).or_insert_with(|| {
            edge_order.push(key);
            PmEdge::new(src_mod.clone(), dst_mod.clone(), false)
        });
        edge.accumulate(&se.kind, &se.from_file, Some(&se.to_file));
        if edge.samples.len() < 5 {
            edge.samples.push(PmSample {
                from_sym: se.from_symbol.clone(),
                to_sym: se.to_symbol.clone(),
                file: se.from_file.clone(),
                line: se.from_line,
                kind: se.kind.clone(),
            });
        }
    }

    // Lift resource links
    let mut res_order: Vec<String> = Vec::new();
    let mut res_map: HashMap<String, PmResource> = HashMap::new();
    for rl in resource_links {
        let Some(src_mod) = resolve_file_to_mod(&rl.file) else {
            continue;
        };
        let res_low = rl.resource_id.to_ascii_lowercase();
        if !res_map.contains_key(&res_low) {
            res_order.push(res_low.clone());
            res_map.insert(
                res_low.clone(),
                PmResource {
                    id: rl.resource_id.clone(),
                    kind: rl.resource_kind.clone(),
                    name: rl.resource_name.clone(),
                    tier: 4,
                },
            );
        }
        let src_low = src_mod.to_ascii_lowercase();
        if let Some(b) = buckets.get_mut(&src_low) {
            b.resource_links_count += 1;
            if matches!(
                rl.resource_kind.as_str(),
                "Database" | "Table" | "Procedure" | "Cache" | "Topic"
            ) {
                b.touches_data_res = true;
                b.data_file_set
                    .insert(rl.file.replace('\\', "/").to_ascii_lowercase());
            }
        }
        let key = (src_low, res_low);
        let edge = edge_map.entry(key.clone()).or_insert_with(|| {
            edge_order.push(key);
            PmEdge::new(src_mod.clone(), rl.resource_id.clone(), true)
        });
        edge.accumulate(&rl.kind, &rl.file, None);
    }

    // Classify modules into architectural tiers (1=Entry, 2=Core, 3=Data, 4=Foundation)
    let mut modules: Vec<PmModule> = Vec::with_capacity(buckets_order.len());
    for low_id in &buckets_order {
        let Some(b) = buckets.remove(low_id) else {
            continue;
        };
        let fan_in = fan_in_sets.get(low_id).map_or(0, HashSet::len);
        let fan_out = fan_out_sets.get(low_id).map_or(0, HashSet::len);
        let instability = if fan_in + fan_out == 0 {
            0.0
        } else {
            fan_out as f64 / (fan_in + fan_out) as f64
        };

        let nm_low = b.name.to_ascii_lowercase();
        let path_data = nm_low.contains("repo")
            || nm_low.contains("data")
            || nm_low.contains("db")
            || nm_low.contains("persist")
            || nm_low.contains("storage")
            || nm_low == "dal"
            || nm_low == "dao"
            || nm_low.contains("migration")
            || nm_low.contains("prisma");
        let touches_data = b.touches_data_res || path_data;
        let data_file_count = if !b.data_file_set.is_empty() {
            b.data_file_set.len()
        } else if path_data {
            b.files.len()
        } else {
            0
        };

        let is_entry_name = matches!(
            nm_low.as_str(),
            "controllers" | "endpoints" | "routes" | "api" | "handlers" | "pages" | "views"
        );
        let is_foundation_name = matches!(
            nm_low.as_str(),
            "models"
                | "entities"
                | "dto"
                | "dtos"
                | "contracts"
                | "types"
                | "interfaces"
                | "shared"
                | "common"
                | "utils"
                | "helpers"
                | "exceptions"
                | "errors"
                | "constants"
                | "config"
        );

        let (tier, tier_reason) = if b.entry_point_count > 0
            || is_entry_name
            || (fan_in == 0 && fan_out > 0 && !touches_data && !is_foundation_name)
        {
            (
                1,
                if b.entry_point_count > 0 {
                    format!(
                        "Contains {} entry point(s) / HTTP handler(s)",
                        b.entry_point_count
                    )
                } else {
                    "Top-level entry/controller module (fan-in 0)".to_owned()
                },
            )
        } else if touches_data
            || matches!(
                nm_low.as_str(),
                "infrastructure" | "infra" | "adapters" | "clients" | "gateways" | "messaging"
            )
        {
            (
                3,
                if b.touches_data_res {
                    format!(
                        "Links to external/data resources ({} link(s))",
                        b.resource_links_count
                    )
                } else {
                    "Data access / persistence / infrastructure module".to_owned()
                },
            )
        } else if (fan_in > 0 && fan_out == 0)
            || is_foundation_name
            || (fan_in == 0 && fan_out == 0 && b.entry_point_count == 0)
        {
            (
                4,
                if fan_in > 0 && fan_out == 0 {
                    format!("Foundation leaf depended on by {fan_in} module(s)")
                } else {
                    "Shared model / utility / foundation module".to_owned()
                },
            )
        } else {
            (2, "Core business / domain orchestration module".to_owned())
        };

        modules.push(PmModule {
            id: b.id,
            name: b.name,
            path: b.path,
            node_kind_override: b.node_kind_override,
            pm_type: b.pm_type,
            sub_kind: None,
            entry_sub_kind: None,
            start_line: None,
            bfs_depth: None,
            methods: Vec::new(),
            implemented_interfaces: Vec::new(),
            is_root_files: b.is_root_files,
            is_merged: false,
            is_sub_project: b.is_sub_project,
            sub_project_id: b.sub_project_id,
            sub_project_kind: b.sub_project_kind,
            files: b.files,
            line_count: b.line_count,
            entry_point_count: b.entry_point_count,
            fan_in,
            fan_out,
            instability,
            touches_data,
            data_file_count,
            tier,
            tier_reason,
            cycle_group: None,
        });
    }

    modules.sort_by(|a, b| a.tier.cmp(&b.tier).then_with(|| a.name.cmp(&b.name)));
    let mut resources: Vec<PmResource> = res_order
        .into_iter()
        .filter_map(|k| res_map.remove(&k))
        .collect();
    resources.sort_by(|a, b| a.name.cmp(&b.name));
    let edges: Vec<PmEdge> = edge_order
        .into_iter()
        .filter_map(|k| edge_map.remove(&k))
        .collect();

    let mut res = PmResult {
        project_id: sel.id.clone(),
        project_name: sel.name.clone(),
        project_path: sel.path.clone(),
        source_root,
        granularity,
        modules,
        resources,
        edges,
        cycles: Vec::new(),
        test_files_excluded: test_excluded,
    };
    detect_cycles(&mut res);
    res
}

#[allow(clippy::too_many_arguments)]
fn try_build_class_map(
    sel: &ProjectInfo,
    all_files: &[PmFile],
    source_files: &[PmFile],
    symbol_edges: &[PmSymbolEdge],
    resource_links: &[PmResourceLink],
    ep_by_file: &HashMap<String, usize>,
    ep_nodes: &[PmEntryPointNode],
    types: &[PmTypeNode],
    functions: &[PmFunctionNode],
    type_edges: &[PmTypeEdge],
) -> Option<PmResult> {
    let allowed_low: HashSet<String> = source_files
        .iter()
        .map(|f| f.path.to_ascii_lowercase())
        .collect();
    let mut file_line_counts: HashMap<String, i64> = HashMap::new();
    for f in source_files {
        file_line_counts.insert(f.path.to_ascii_lowercase(), f.line_count.unwrap_or(0));
    }

    let is_allowed_file = |p: &str| -> bool {
        !p.trim().is_empty()
            && !is_ignored_pm_file(p)
            && (allowed_low.is_empty() || allowed_low.contains(&p.to_ascii_lowercase()))
    };

    let mut interfaces: HashSet<String> = HashSet::new();
    let mut classes_order: Vec<String> = Vec::new();
    let mut classes: HashMap<String, ClassCandidate> = HashMap::new();
    let mut file_to_classes_order: Vec<String> = Vec::new();
    let mut file_to_classes: HashMap<String, (String, Vec<String>)> = HashMap::new();

    for t in types {
        if t.is_test || !is_allowed_file(&t.file_path) {
            continue;
        }
        let clean_name = strip_generic_arity(&t.name);
        if clean_name.trim().is_empty() {
            continue;
        }
        if matches!(t.sub_kind.as_str(), "enum" | "delegate" | "namespace") {
            continue;
        }
        if t.sub_kind == "interface" {
            interfaces.insert(clean_name.to_ascii_lowercase());
            continue;
        }

        let cname_low = clean_name.to_ascii_lowercase();
        if let Some(cand) = classes.get_mut(&cname_low) {
            cand.line_count += t.line_count.unwrap_or(0);
            if cand.start_line.is_none() && t.start_line.is_some() {
                cand.start_line = t.start_line;
                cand.primary_file.clone_from(&t.file_path);
            }
            cand.add_file(&t.file_path);
            for m in &t.methods {
                if !is_ctor_or_noise_method(&m.name) {
                    cand.try_add_method(m.clone());
                }
            }
        } else {
            let mut cand = ClassCandidate {
                id: format!("pm:cls:{clean_name}"),
                name: clean_name.clone(),
                sub_kind: t.sub_kind.clone(),
                primary_file: t.file_path.clone(),
                start_line: t.start_line,
                line_count: t.line_count.unwrap_or(0),
                files: Vec::new(),
                files_low: HashSet::new(),
                methods_order: Vec::new(),
                methods: HashMap::new(),
                implemented_interfaces: HashSet::new(),
                implemented_interfaces_display: Vec::new(),
                entry_point_count: 0,
                external_callers_count: 0,
                touches_data: false,
                data_file_count: 0,
                resource_link_count: 0,
                outgoing_call_count: 0,
                incoming_call_count: 0,
            };
            cand.add_file(&t.file_path);
            for m in &t.methods {
                if !is_ctor_or_noise_method(&m.name) {
                    cand.try_add_method(m.clone());
                }
            }
            classes_order.push(cname_low.clone());
            classes.insert(cname_low, cand);
        }

        let fp_low = t.file_path.to_ascii_lowercase();
        let f_entry = file_to_classes.entry(fp_low.clone()).or_insert_with(|| {
            file_to_classes_order.push(fp_low);
            (t.file_path.clone(), Vec::new())
        });
        if !f_entry
            .1
            .iter()
            .any(|x| x.eq_ignore_ascii_case(&clean_name))
        {
            f_entry.1.push(clean_name);
        }
    }

    let mut file_to_primary: HashMap<String, String> = HashMap::new();
    let mut file_to_fn_names: HashMap<String, HashSet<String>> = HashMap::new();
    for f in functions {
        if !f.is_test && is_allowed_file(&f.file_path) {
            file_to_fn_names
                .entry(f.file_path.to_ascii_lowercase())
                .or_default()
                .insert(f.name.to_ascii_lowercase());
        }
    }

    for fp_low in &file_to_classes_order {
        let (orig_fp, cls_names) = &file_to_classes[fp_low];
        let base_fn = file_stem_without_ext(orig_fp);
        if let Some(m) = cls_names
            .iter()
            .find(|c| c.eq_ignore_ascii_case(base_fn))
        {
            file_to_primary.insert(fp_low.clone(), m.clone());
            continue;
        }
        if file_to_fn_names
            .get(fp_low)
            .is_some_and(|fns| fns.contains(&base_fn.to_ascii_lowercase()))
        {
            continue;
        }
        // Stable max by `(methods.len(), line_count)`
        let mut best = &cls_names[0];
        let mut best_key = {
            let c = &classes[&best.to_ascii_lowercase()];
            (c.methods.len(), c.line_count)
        };
        for cand_name in &cls_names[1..] {
            let c = &classes[&cand_name.to_ascii_lowercase()];
            let k = (c.methods.len(), c.line_count);
            if k.0 > best_key.0 || (k.0 == best_key.0 && k.1 > best_key.1) {
                best = cand_name;
                best_key = k;
            }
        }
        file_to_primary.insert(fp_low.clone(), best.clone());
    }

    for fn_node in functions {
        if fn_node.is_test
            || !is_allowed_file(&fn_node.file_path)
            || is_ctor_or_noise_method(&fn_node.name)
        {
            continue;
        }
        let enc_name = strip_generic_arity(fn_node.enclosing_type_name.as_deref().unwrap_or(""));
        if !enc_name.is_empty()
            && let Some(enc_cand) = classes.get_mut(&enc_name.to_ascii_lowercase())
        {
            enc_cand.set_method(PmMethod {
                name: fn_node.name.clone(),
                file_path: Some(fn_node.file_path.clone()),
                line: fn_node.start_line,
            });
            enc_cand.add_file(&fn_node.file_path);
            continue;
        }

        let fp_low = fn_node.file_path.to_ascii_lowercase();
        if let Some(prim_name) = file_to_primary.get(&fp_low)
            && let Some(file_cand) = classes.get_mut(&prim_name.to_ascii_lowercase())
        {
            file_cand.set_method(PmMethod {
                name: fn_node.name.clone(),
                file_path: Some(fn_node.file_path.clone()),
                line: fn_node.start_line,
            });
            continue;
        }

        let mod_name = derive_file_module_name(&fn_node.file_path, |cand| {
            classes.contains_key(&cand.to_ascii_lowercase())
        });
        let mod_low = mod_name.to_ascii_lowercase();
        if !classes.contains_key(&mod_low) {
            let lc = file_line_counts
                .get(&fp_low)
                .copied()
                .unwrap_or_else(|| fn_node.line_count.unwrap_or(0));
            let cand = ClassCandidate {
                id: format!("pm:cls:{mod_name}"),
                name: mod_name.clone(),
                sub_kind: "module".into(),
                primary_file: fn_node.file_path.clone(),
                start_line: Some(fn_node.start_line.unwrap_or(1)),
                line_count: lc,
                files: Vec::new(),
                files_low: HashSet::new(),
                methods_order: Vec::new(),
                methods: HashMap::new(),
                implemented_interfaces: HashSet::new(),
                implemented_interfaces_display: Vec::new(),
                entry_point_count: 0,
                external_callers_count: 0,
                touches_data: false,
                data_file_count: 0,
                resource_link_count: 0,
                outgoing_call_count: 0,
                incoming_call_count: 0,
            };
            classes_order.push(mod_low.clone());
            classes.insert(mod_low.clone(), cand);
        }
        file_to_primary.insert(fp_low, mod_name);
        if let Some(mc) = classes.get_mut(&mod_low) {
            mc.add_file(&fn_node.file_path);
            mc.set_method(PmMethod {
                name: fn_node.name.clone(),
                file_path: Some(fn_node.file_path.clone()),
                line: fn_node.start_line,
            });
        }
    }

    let mut ensure_file_mod = |fp: &str| {
        if fp.trim().is_empty() || !is_allowed_file(fp) {
            return;
        }
        let fp_low = fp.to_ascii_lowercase();
        if file_to_primary.contains_key(&fp_low) {
            return;
        }
        let mod_name =
            derive_file_module_name(fp, |cand| classes.contains_key(&cand.to_ascii_lowercase()));
        let mod_low = mod_name.to_ascii_lowercase();
        if !classes.contains_key(&mod_low) {
            let lc = file_line_counts.get(&fp_low).copied().unwrap_or(1);
            let cand = ClassCandidate {
                id: format!("pm:cls:{mod_name}"),
                name: mod_name.clone(),
                sub_kind: "module".into(),
                primary_file: fp.to_owned(),
                start_line: Some(1),
                line_count: lc,
                files: Vec::new(),
                files_low: HashSet::new(),
                methods_order: Vec::new(),
                methods: HashMap::new(),
                implemented_interfaces: HashSet::new(),
                implemented_interfaces_display: Vec::new(),
                entry_point_count: 0,
                external_callers_count: 0,
                touches_data: false,
                data_file_count: 0,
                resource_link_count: 0,
                outgoing_call_count: 0,
                incoming_call_count: 0,
            };
            classes_order.push(mod_low.clone());
            classes.insert(mod_low.clone(), cand);
        }
        if let Some(mc) = classes.get_mut(&mod_low) {
            mc.add_file(fp);
        }
        file_to_primary.insert(fp_low, mod_name);
    };

    for ep in ep_nodes {
        ensure_file_mod(&ep.file_path);
        for tf in &ep.target_files {
            ensure_file_mod(tf);
        }
    }
    for f in all_files {
        if ep_by_file.contains_key(&f.path.to_ascii_lowercase()) {
            ensure_file_mod(&f.path);
        }
    }
    for rl in resource_links {
        ensure_file_mod(&rl.file);
    }
    for se in symbol_edges {
        ensure_file_mod(&se.from_file);
        ensure_file_mod(&se.to_file);
    }

    for k in &classes_order {
        if let Some(cand) = classes.get_mut(k)
            && cand.line_count == 0
        {
            cand.line_count = cand
                .files_low
                .iter()
                .map(|fl| file_line_counts.get(fl).copied().unwrap_or(0))
                .sum();
        }
    }

    if classes.is_empty() {
        return None;
    }

    // Build interface -> concrete class implementations map
    let mut iface_to_impls: HashMap<String, Vec<String>> = HashMap::new();
    let mut register_impl = |concrete: &str, iface: &str, classes_map: &mut HashMap<String, ClassCandidate>| {
        let Some(c) = classes_map.get_mut(&concrete.to_ascii_lowercase()) else {
            return;
        };
        let c_canon_name = c.name.clone();
        c.add_interface(iface);
        let list = iface_to_impls
            .entry(iface.to_ascii_lowercase())
            .or_default();
        if !list.iter().any(|x| x.eq_ignore_ascii_case(&c_canon_name)) {
            list.push(c_canon_name);
        }
    };

    for te in type_edges {
        if !matches!(te.kind.as_str(), "IMPLEMENTS" | "INHERITS_FROM") {
            continue;
        }
        let mut from_name = strip_generic_arity(&te.from_symbol);
        let to_name = strip_generic_arity(&te.to_symbol);
        if from_name.is_empty() || to_name.is_empty() {
            continue;
        }
        if !classes.contains_key(&from_name.to_ascii_lowercase())
            && !te.from_file.is_empty()
            && let Some(pc) = file_to_primary.get(&te.from_file.to_ascii_lowercase())
        {
            from_name.clone_from(pc);
        }
        if !classes.contains_key(&from_name.to_ascii_lowercase()) {
            continue;
        }
        let to_low = to_name.to_ascii_lowercase();
        if interfaces.contains(&to_low)
            || (!classes.contains_key(&to_low) && looks_like_interface_name(&to_name))
        {
            register_impl(&from_name, &to_name, &mut classes);
        }
    }

    for se in symbol_edges {
        if !matches!(se.kind.as_str(), "IMPLEMENTS" | "INHERITS_FROM") {
            continue;
        }
        let mut from_name = strip_generic_arity(se.from_symbol.as_deref().unwrap_or(""));
        let to_name = strip_generic_arity(se.to_symbol.as_deref().unwrap_or(""));
        if !classes.contains_key(&from_name.to_ascii_lowercase())
            && !se.from_file.is_empty()
            && let Some(pc) = file_to_primary.get(&se.from_file.to_ascii_lowercase())
        {
            from_name.clone_from(pc);
        }
        if from_name.is_empty()
            || to_name.is_empty()
            || !classes.contains_key(&from_name.to_ascii_lowercase())
        {
            continue;
        }
        let to_low = to_name.to_ascii_lowercase();
        if interfaces.contains(&to_low)
            || (!classes.contains_key(&to_low) && looks_like_interface_name(&to_name))
        {
            register_impl(&from_name, &to_name, &mut classes);
        }
    }

    let resolve_source_class =
        |symbol: Option<&str>, file: &str, classes_map: &HashMap<String, ClassCandidate>| -> Option<String> {
            let clean = strip_generic_arity(symbol.unwrap_or(""));
            if !clean.is_empty()
                && let Some(c) = classes_map.get(&clean.to_ascii_lowercase())
                && (file.is_empty() || c.files_low.contains(&file.to_ascii_lowercase()))
            {
                return Some(c.name.clone());
            }
            if !file.is_empty()
                && let Some(prim) = file_to_primary.get(&file.to_ascii_lowercase())
                && let Some(pc) = classes_map.get(&prim.to_ascii_lowercase())
            {
                return Some(pc.name.clone());
            }
            if !clean.is_empty()
                && let Some(fb) = classes_map.get(&clean.to_ascii_lowercase())
            {
                return Some(fb.name.clone());
            }
            None
        };

    let resolve_target_classes = |symbol: Option<&str>,
                                  file: &str,
                                  src_class: Option<&str>,
                                  allow_ifaces: bool,
                                  from_file: Option<&str>,
                                  classes_map: &HashMap<String, ClassCandidate>|
     -> Vec<String> {
        let clean = strip_generic_arity(symbol.unwrap_or(""));
        let clean_low = clean.to_ascii_lowercase();
        if !clean.is_empty() {
            if let Some(c) = classes_map.get(&clean_low)
                && (file.is_empty() || c.files_low.contains(&file.to_ascii_lowercase()))
            {
                return vec![c.name.clone()];
            }
            if allow_ifaces
                && let Some(impls) = iface_to_impls.get(&clean_low)
                && !impls.is_empty()
            {
                if let Some(sc_name) = src_class
                    && let Some(sc) = classes_map.get(&sc_name.to_ascii_lowercase())
                    && sc.implemented_interfaces.contains(&clean_low)
                {
                    return Vec::new();
                }
                return match src_class {
                    None => impls.clone(),
                    Some(sc_name) => impls
                        .iter()
                        .filter(|t| !t.eq_ignore_ascii_case(sc_name))
                        .cloned()
                        .collect(),
                };
            }
        }
        if let Some(ff) = from_file
            && !ff.is_empty()
            && !file.is_empty()
            && ff.eq_ignore_ascii_case(file)
        {
            return Vec::new();
        }
        if !file.is_empty()
            && let Some(prim) = file_to_primary.get(&file.to_ascii_lowercase())
            && let Some(pc) = classes_map.get(&prim.to_ascii_lowercase())
        {
            return vec![pc.name.clone()];
        }
        if !clean.is_empty()
            && let Some(fb) = classes_map.get(&clean_low)
        {
            return vec![fb.name.clone()];
        }
        Vec::new()
    };

    // Collect raw class -> class edges
    let mut raw_edge_order: Vec<(String, String)> = Vec::new();
    let mut raw_class_edges: HashMap<(String, String), PmEdge> = HashMap::new();
    let mut inbound_refs: HashMap<String, Vec<String>> = HashMap::new();

    let mut add_class_edge = |src_name: &str,
                              tgt_name: &str,
                              kind: &str,
                              from_file: &str,
                              to_file: Option<&str>,
                              from_sym: Option<&str>,
                              to_sym: Option<&str>,
                              line: Option<i64>,
                              classes_map: &mut HashMap<String, ClassCandidate>| {
        if src_name.eq_ignore_ascii_case(tgt_name) {
            return;
        }
        let s_low = src_name.to_ascii_lowercase();
        let t_low = tgt_name.to_ascii_lowercase();
        let (src_id, src_canon, src_methods_len) = {
            let sc = &classes_map[&s_low];
            (sc.id.clone(), sc.name.clone(), sc.methods.len())
        };
        if kind == "USES_TYPE" && src_methods_len == 0 {
            return;
        }
        let (tgt_id, tgt_canon) = {
            let tc = &classes_map[&t_low];
            (tc.id.clone(), tc.name.clone())
        };

        let refs = inbound_refs.entry(t_low.clone()).or_default();
        if !refs.iter().any(|r| r.eq_ignore_ascii_case(&src_canon)) {
            refs.push(src_canon.clone());
        }

        let key = (src_id.clone(), tgt_id.clone());
        let edge = raw_class_edges.entry(key.clone()).or_insert_with(|| {
            raw_edge_order.push(key);
            PmEdge::new(src_id, tgt_id, false)
        });
        edge.accumulate(kind, from_file, to_file);
        if edge.samples.len() < MAX_SAMPLES_PER_EDGE {
            edge.samples.push(PmSample {
                from_sym: Some(
                    from_sym
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&src_canon)
                        .to_owned(),
                ),
                to_sym: Some(
                    to_sym
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&tgt_canon)
                        .to_owned(),
                ),
                file: from_file.to_owned(),
                line,
                kind: kind.to_ascii_uppercase(),
            });
        }
        if kind != "USES_TYPE" {
            if let Some(sc) = classes_map.get_mut(&s_low) {
                sc.outgoing_call_count += 1;
            }
            if let Some(tc) = classes_map.get_mut(&t_low) {
                tc.incoming_call_count += 1;
            }
        }
    };

    let mut seen_raw_edges: HashSet<(String, String, String, String, String, Option<i64>)> =
        HashSet::new();

    for te in type_edges {
        if te.is_external_caller {
            let tgts = resolve_target_classes(
                Some(&te.to_symbol),
                &te.to_file,
                None,
                true,
                None,
                &classes,
            );
            for tgt in tgts {
                if let Some(c) = classes.get_mut(&tgt.to_ascii_lowercase()) {
                    c.external_callers_count += 1;
                }
            }
            continue;
        }
        if te.kind == "IMPLEMENTS" {
            continue;
        }
        seen_raw_edges.insert((
            te.from_file.clone(),
            te.to_file.clone(),
            te.from_symbol.clone(),
            te.to_symbol.clone(),
            te.kind.to_ascii_uppercase(),
            te.line,
        ));
        let Some(src) = resolve_source_class(Some(&te.from_symbol), &te.from_file, &classes) else {
            continue;
        };
        let is_inh = te.kind == "INHERITS_FROM";
        let tgts = resolve_target_classes(
            Some(&te.to_symbol),
            &te.to_file,
            Some(&src),
            !is_inh,
            Some(&te.from_file),
            &classes,
        );
        for tgt in tgts {
            add_class_edge(
                &src,
                &tgt,
                &te.kind,
                &te.from_file,
                Some(&te.to_file),
                Some(&te.from_symbol),
                Some(&te.to_symbol),
                te.line,
                &mut classes,
            );
        }
    }

    for se in symbol_edges {
        if se.kind == "IMPLEMENTS" {
            continue;
        }
        let key = (
            se.from_file.clone(),
            se.to_file.clone(),
            se.from_symbol.clone().unwrap_or_default(),
            se.to_symbol.clone().unwrap_or_default(),
            se.kind.to_ascii_uppercase(),
            se.from_line,
        );
        if !seen_raw_edges.insert(key) {
            continue;
        }
        let Some(src) = resolve_source_class(se.from_symbol.as_deref(), &se.from_file, &classes)
        else {
            continue;
        };
        let is_inh = se.kind == "INHERITS_FROM";
        let tgts = resolve_target_classes(
            se.to_symbol.as_deref(),
            &se.to_file,
            Some(&src),
            !is_inh,
            Some(&se.from_file),
            &classes,
        );
        for tgt in tgts {
            add_class_edge(
                &src,
                &tgt,
                &se.kind,
                &se.from_file,
                Some(&se.to_file),
                se.from_symbol.as_deref(),
                se.to_symbol.as_deref(),
                se.from_line,
                &mut classes,
            );
        }
    }

    // Map EntryPoints to classes
    let mut ep_targets: HashMap<String, Vec<String>> = HashMap::new();
    for ep in ep_nodes {
        let mut tgts: Vec<String> = Vec::new();
        fn push_unique_ci(tgts: &mut Vec<String>, t: String) {
            if !tgts.iter().any(|x| x.eq_ignore_ascii_case(&t)) {
                tgts.push(t);
            }
        }
        if !ep.file_path.is_empty() {
            for r in resolve_target_classes(None, &ep.file_path, None, true, None, &classes) {
                push_unique_ci(&mut tgts, r);
            }
        }
        if tgts.is_empty() {
            for (i, sym) in ep.target_symbols.iter().enumerate() {
                let tf = ep
                    .target_files
                    .get(i)
                    .map(String::as_str)
                    .unwrap_or(&ep.file_path);
                for r in resolve_target_classes(Some(sym), tf, None, true, None, &classes) {
                    push_unique_ci(&mut tgts, r);
                }
            }
        }
        if tgts.is_empty() {
            for tf in &ep.target_files {
                for r in resolve_target_classes(None, tf, None, true, None, &classes) {
                    push_unique_ci(&mut tgts, r);
                }
            }
        }
        if !tgts.is_empty() {
            for t in &tgts {
                if let Some(c) = classes.get_mut(&t.to_ascii_lowercase()) {
                    c.entry_point_count += 1;
                }
            }
            ep_targets.insert(ep.id.to_ascii_lowercase(), tgts);
        }
    }

    for (file_low, &cnt) in ep_by_file {
        if let Some(prim) = file_to_primary.get(file_low)
            && let Some(c) = classes.get_mut(&prim.to_ascii_lowercase())
            && c.entry_point_count == 0
        {
            c.entry_point_count += cnt;
        }
    }

    let is_behavioral = |c: &ClassCandidate| -> bool {
        !c.methods.is_empty()
            || c.outgoing_call_count > 0
            || c.entry_point_count > 0
            || (c.sub_kind == "module" && (c.resource_link_count > 0 || c.incoming_call_count > 0))
    };

    for link in resource_links {
        if link.resource_id.trim().is_empty() {
            continue;
        }
        if let Some(owner) = resolve_source_class(link.symbol.as_deref(), &link.file, &classes) {
            let o_low = owner.to_ascii_lowercase();
            let direct = classes
                .get(&o_low)
                .is_some_and(|c| is_behavioral(c) || c.sub_kind == "module");
            if direct {
                if let Some(c) = classes.get_mut(&o_low) {
                    c.resource_link_count += 1;
                }
            } else if let Some(refs) = inbound_refs.get(&o_low) {
                for rname in refs {
                    if let Some(rc) = classes.get_mut(&rname.to_ascii_lowercase()) {
                        rc.resource_link_count += 1;
                    }
                }
            }
        }
    }

    let mut behavioral: Vec<ClassCandidate> = classes_order
        .iter()
        .filter_map(|k| classes.get(k))
        .filter(|c| is_behavioral(c))
        .cloned()
        .collect();
    if behavioral.is_empty() {
        return None;
    }

    let cand_ids_low: HashSet<String> = behavioral
        .iter()
        .map(|c| c.id.to_ascii_lowercase())
        .collect();
    let mut prov_fan_out: HashMap<String, usize> = HashMap::new();
    let mut prov_fan_in: HashMap<String, usize> = HashMap::new();
    for k in &raw_edge_order {
        let e = &raw_class_edges[k];
        let s_low = e.source_id.to_ascii_lowercase();
        let t_low = e.target_id.to_ascii_lowercase();
        if cand_ids_low.contains(&s_low) && cand_ids_low.contains(&t_low) {
            *prov_fan_out.entry(s_low).or_insert(0) += 1;
            *prov_fan_in.entry(t_low).or_insert(0) += 1;
        }
    }

    if behavioral.len() > 15 {
        let connected: Vec<ClassCandidate> = behavioral
            .iter()
            .filter(|c| {
                let id_low = c.id.to_ascii_lowercase();
                prov_fan_in.get(&id_low).copied().unwrap_or(0) > 0
                    || prov_fan_out.get(&id_low).copied().unwrap_or(0) > 0
                    || c.resource_link_count > 0
                    || c.entry_point_count > 0
                    || c.external_callers_count > 0
            })
            .cloned()
            .collect();
        if !connected.is_empty() {
            behavioral = connected;
        }
    }

    if behavioral.len() > MAX_CLASSES {
        behavioral.sort_by(|a, b| {
            let a_low = a.id.to_ascii_lowercase();
            let b_low = b.id.to_ascii_lowercase();
            let a_deg = prov_fan_in.get(&a_low).copied().unwrap_or(0)
                + prov_fan_out.get(&a_low).copied().unwrap_or(0)
                + a.resource_link_count;
            let b_deg = prov_fan_in.get(&b_low).copied().unwrap_or(0)
                + prov_fan_out.get(&b_low).copied().unwrap_or(0)
                + b.resource_link_count;
            (b.entry_point_count > 0)
                .cmp(&(a.entry_point_count > 0))
                .then_with(|| (b.external_callers_count > 0).cmp(&(a.external_callers_count > 0)))
                .then_with(|| b_deg.cmp(&a_deg))
                .then_with(|| b.methods.len().cmp(&a.methods.len()))
                .then_with(|| b.line_count.cmp(&a.line_count))
                .then_with(|| a.name.cmp(&b.name))
        });
        behavioral.truncate(MAX_CLASSES);
    }

    let mut active_by_id: HashMap<String, ClassCandidate> = HashMap::new();
    let mut active_by_name: HashMap<String, usize> = HashMap::new();
    for (idx, c) in behavioral.iter().enumerate() {
        active_by_id.insert(c.id.to_ascii_lowercase(), c.clone());
        active_by_name.insert(c.name.to_ascii_lowercase(), idx);
    }

    let mut modules: Vec<PmModule> = Vec::new();
    let mut edges: Vec<PmEdge> = Vec::new();

    // 1. Orbit 0 EntryPoint & Endpoint nodes (round-robin per target class)
    let mut target_group_order: Vec<String> = Vec::new();
    let mut by_target: HashMap<String, Vec<&PmEntryPointNode>> = HashMap::new();
    for ep in ep_nodes {
        let Some(tgts) = ep_targets.get(&ep.id.to_ascii_lowercase()) else {
            continue;
        };
        let Some(first_active) = tgts
            .iter()
            .find(|t| active_by_name.contains_key(&t.to_ascii_lowercase()))
        else {
            continue;
        };
        let key_low = first_active.to_ascii_lowercase();
        let list = by_target.entry(key_low.clone()).or_insert_with(|| {
            target_group_order.push(key_low);
            Vec::new()
        });
        list.push(ep);
    }
    for list in by_target.values_mut() {
        list.sort_by(|a, b| {
            a.kind
                .to_ascii_lowercase()
                .cmp(&b.kind.to_ascii_lowercase())
                .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
        });
    }

    let mut active_eps: Vec<&PmEntryPointNode> = Vec::new();
    let max_limit = MAX_ENTRY_POINT_NODES.max(by_target.len() * 4).min(100);
    let mut round = 0usize;
    loop {
        let mut added_any = false;
        for tkey in &target_group_order {
            let tlist = &by_target[tkey];
            if round < tlist.len() && active_eps.len() < max_limit {
                active_eps.push(tlist[round]);
                added_any = true;
            }
        }
        round += 1;
        if !added_any || active_eps.len() >= max_limit {
            break;
        }
    }

    for ep in active_eps {
        let ep_mod_id = format!("pm:ep:{}", ep.id);
        let ep_kind = if ep.kind.is_empty() {
            "EntryPoint"
        } else {
            ep.kind.as_str()
        };
        let mut ep_files = Vec::new();
        if !ep.file_path.is_empty() {
            ep_files.push(ep.file_path.clone());
        }
        modules.push(PmModule {
            id: ep_mod_id.clone(),
            name: ep.name.clone(),
            path: ep.file_path.clone(),
            node_kind_override: Some(ep_kind.to_owned()),
            pm_type: Some("entrypoint".into()),
            sub_kind: None,
            entry_sub_kind: ep.sub_kind.clone(),
            start_line: ep.line,
            bfs_depth: Some(0),
            methods: Vec::new(),
            implemented_interfaces: Vec::new(),
            is_root_files: false,
            is_merged: false,
            is_sub_project: false,
            sub_project_id: None,
            sub_project_kind: None,
            files: ep_files,
            line_count: 1,
            entry_point_count: 1,
            fan_in: 0,
            fan_out: 0,
            instability: 0.0,
            touches_data: false,
            data_file_count: 0,
            tier: 0,
            tier_reason: format!("{ep_kind} (Orbit 0)"),
            cycle_group: None,
        });

        if let Some(tgts) = ep_targets.get(&ep.id.to_ascii_lowercase()) {
            for tgt_name in tgts {
                let Some(&c_idx) = active_by_name.get(&tgt_name.to_ascii_lowercase()) else {
                    continue;
                };
                let tgt_cand = &behavioral[c_idx];
                let mut ep_edge = PmEdge::new(ep_mod_id.clone(), tgt_cand.id.clone(), false);
                let eff_from_file = if ep.file_path.is_empty() {
                    &tgt_cand.primary_file
                } else {
                    &ep.file_path
                };
                ep_edge.accumulate("EXPOSED_BY", eff_from_file, Some(&tgt_cand.primary_file));
                ep_edge.samples.push(PmSample {
                    from_sym: Some(ep.name.clone()),
                    to_sym: Some(tgt_cand.name.clone()),
                    file: tgt_cand.primary_file.clone(),
                    line: ep.line.or(tgt_cand.start_line),
                    kind: "EXPOSED_BY".into(),
                });
                edges.push(ep_edge);
            }
        }
    }

    // 2. Class -> Class edges among active behavioral classes
    let mut class_adj: HashMap<String, Vec<String>> = HashMap::new();
    let mut class_in_deg: HashMap<String, usize> = HashMap::new();
    for c in &behavioral {
        class_adj.insert(c.id.to_ascii_lowercase(), Vec::new());
        class_in_deg.insert(c.id.to_ascii_lowercase(), 0);
    }

    let mut kept_class_edges: Vec<PmEdge> = raw_edge_order
        .iter()
        .filter_map(|k| raw_class_edges.get(k))
        .filter(|e| {
            active_by_id.contains_key(&e.source_id.to_ascii_lowercase())
                && active_by_id.contains_key(&e.target_id.to_ascii_lowercase())
        })
        .cloned()
        .collect();
    kept_class_edges.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| a.source_id.cmp(&b.source_id))
            .then_with(|| a.target_id.cmp(&b.target_id))
    });
    for edge in kept_class_edges {
        let s_low = edge.source_id.to_ascii_lowercase();
        let t_low = edge.target_id.to_ascii_lowercase();
        if let Some(adj) = class_adj.get_mut(&s_low) {
            adj.push(edge.target_id.clone());
        }
        *class_in_deg.entry(t_low).or_insert(0) += 1;
        edges.push(edge);
    }

    // 3. Link resources to active classes (needed before dynamic orbit sizing)
    let mut resources: Vec<PmResource> = Vec::new();
    let mut resolved_res_links: Vec<(usize, &PmResourceLink)> = Vec::new();
    for link in resource_links {
        if link.resource_id.trim().is_empty() {
            continue;
        }
        let Some(owner_name) = resolve_source_class(link.symbol.as_deref(), &link.file, &classes)
        else {
            continue;
        };
        let o_low = owner_name.to_ascii_lowercase();
        if let Some(&c_idx) = active_by_name.get(&o_low) {
            resolved_res_links.push((c_idx, link));
        } else if let Some(refs) = inbound_refs.get(&o_low) {
            for rname in refs {
                if let Some(&rc_idx) = active_by_name.get(&rname.to_ascii_lowercase()) {
                    resolved_res_links.push((rc_idx, link));
                }
            }
        }
    }

    let mut res_group_order: Vec<String> = Vec::new();
    type ResGroup<'a> = (String, Vec<(usize, &'a PmResourceLink)>);
    let mut res_groups: HashMap<String, ResGroup<'_>> = HashMap::new();
    for (c_idx, link) in resolved_res_links {
        let rid_low = link.resource_id.to_ascii_lowercase();
        let entry = res_groups.entry(rid_low.clone()).or_insert_with(|| {
            res_group_order.push(rid_low);
            (link.resource_id.clone(), Vec::new())
        });
        entry.1.push((c_idx, link));
    }
    let mut sorted_res_groups: Vec<(String, Vec<(usize, &PmResourceLink)>)> = res_group_order
        .into_iter()
        .filter_map(|k| res_groups.remove(&k))
        .collect();
    sorted_res_groups.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
    sorted_res_groups.truncate(MAX_RESOURCES);

    let mut res_edge_order: Vec<(String, String)> = Vec::new();
    let mut res_edges: HashMap<(String, String), PmEdge> = HashMap::new();
    let mut data_files_by_cls: HashMap<usize, HashSet<String>> = HashMap::new();

    for (_, grp) in sorted_res_groups {
        let first = grp[0].1;
        let canon_rk = {
            let p = parse_node_kind_canonical(&first.resource_kind);
            if p.is_empty() {
                first.resource_kind.as_str()
            } else {
                p
            }
        };
        let is_data = DATA_RESOURCE_KINDS.contains(&canon_rk);
        resources.push(PmResource {
            id: first.resource_id.clone(),
            kind: canon_rk.to_owned(),
            name: first.resource_name.clone(),
            tier: if is_data { 6 } else { 5 },
        });

        for (c_idx, link) in grp {
            let cand_id = behavioral[c_idx].id.clone();
            let cand_name = behavioral[c_idx].name.clone();
            let key = (cand_id.clone(), link.resource_id.clone());
            let edge = res_edges.entry(key.clone()).or_insert_with(|| {
                res_edge_order.push(key);
                PmEdge::new(cand_id, link.resource_id.clone(), true)
            });
            edge.accumulate(&link.kind, &link.file, None);
            if edge.samples.len() < MAX_SAMPLES_PER_EDGE {
                edge.samples.push(PmSample {
                    from_sym: Some(link.symbol.clone().unwrap_or(cand_name)),
                    to_sym: Some(link.resource_name.clone()),
                    file: link.file.clone(),
                    line: link.line,
                    kind: link.kind.to_ascii_uppercase(),
                });
            }
            if is_data {
                behavioral[c_idx].touches_data = true;
                let set = data_files_by_cls.entry(c_idx).or_default();
                set.insert(link.file.to_ascii_lowercase());
                behavioral[c_idx].data_file_count = set.len();
            }
        }
    }

    let mut sorted_res_edges: Vec<PmEdge> = res_edge_order
        .into_iter()
        .filter_map(|k| res_edges.remove(&k))
        .collect();
    sorted_res_edges.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| a.target_id.cmp(&b.target_id))
    });
    edges.extend(sorted_res_edges);

    // 4. Topological longest-path orbit layering on behavioral classes (dynamic, max 10 orbits total)
    let has_entries = !modules.is_empty();
    let has_non_data_res = resources.iter().any(|r| r.tier == 5);
    let has_data_res = resources.iter().any(|r| r.tier == 6);
    let reserved_orbits =
        usize::from(has_entries) + usize::from(has_non_data_res) + usize::from(has_data_res);
    let max_class_orbits = crate::views_project::MAX_DYNAMIC_ORBITS
        .saturating_sub(reserved_orbits)
        .max(1);

    let class_ids: Vec<String> = behavioral
        .iter()
        .map(|c| c.id.to_ascii_lowercase())
        .collect();
    let class_edges: Vec<(String, String)> = class_adj
        .iter()
        .flat_map(|(src, tgts)| {
            tgts.iter()
                .map(move |tgt| (src.clone(), tgt.to_ascii_lowercase()))
        })
        .collect();
    let (class_orbits, raw_depths, max_class_orbit) =
        crate::views_project::compute_topological_orbit_layers(
            &class_ids,
            &class_edges,
            max_class_orbits,
        );

    let class_offset = usize::from(has_entries);
    let max_code_tier = if behavioral.is_empty() {
        0
    } else {
        class_offset + max_class_orbit
    };
    let non_data_tier = if !has_entries && behavioral.is_empty() {
        0
    } else {
        (max_code_tier + 1).min(crate::views_project::MAX_DYNAMIC_ORBITS - 1)
    };
    let data_tier = if !has_entries && behavioral.is_empty() && !has_non_data_res {
        0
    } else if has_non_data_res {
        (non_data_tier + 1).min(crate::views_project::MAX_DYNAMIC_ORBITS - 1)
    } else {
        (max_code_tier + 1).min(crate::views_project::MAX_DYNAMIC_ORBITS - 1)
    };
    for res in &mut resources {
        let is_data = DATA_RESOURCE_KINDS.contains(&res.kind.as_str());
        res.tier = if is_data {
            data_tier as i32
        } else {
            non_data_tier as i32
        };
    }

    // 5. Materialize behavioral Class modules on dynamic topological orbits
    let mut ordered_indices: Vec<usize> = (0..behavioral.len()).collect();
    ordered_indices.sort_by(|&ia, &ib| {
        let ca = &behavioral[ia];
        let cb = &behavioral[ib];
        let da = raw_depths
            .get(&ca.id.to_ascii_lowercase())
            .copied()
            .unwrap_or(0);
        let db = raw_depths
            .get(&cb.id.to_ascii_lowercase())
            .copied()
            .unwrap_or(0);
        da.cmp(&db).then_with(|| ca.name.cmp(&cb.name))
    });

    for idx in ordered_indices {
        let c = &behavioral[idx];
        let id_low = c.id.to_ascii_lowercase();
        let raw_depth = raw_depths.get(&id_low).copied().unwrap_or(0);
        let orbit = class_orbits.get(&id_low).copied().unwrap_or(0);
        let tier = (class_offset + orbit).min(crate::views_project::MAX_DYNAMIC_ORBITS - 1) as i32;
        let depth = (raw_depth + class_offset) as i32;
        let tier_reason = if raw_depth == 0 && c.entry_point_count > 0 {
            format!(
                "Direct handler for {} entrypoint/endpoint(s) (Topological Layer {tier})",
                c.entry_point_count
            )
        } else if raw_depth == 0 {
            format!("Topological root class (in-degree 0, Layer {tier})")
        } else {
            format!("Topological depth {raw_depth} (longest call chain, Layer {tier})")
        };
        let mut distinct_out: HashSet<String> = HashSet::new();
        if let Some(adj) = class_adj.get(&id_low) {
            for t in adj {
                distinct_out.insert(t.to_ascii_lowercase());
            }
        }
        let fan_out = distinct_out.len();
        let fan_in = class_in_deg.get(&id_low).copied().unwrap_or(0);
        let total = fan_in + fan_out;
        let instability = if total == 0 {
            0.5
        } else {
            (fan_out as f64) / (total as f64)
        };

        let mut sorted_files = c.files.clone();
        sorted_files.sort_by_key(|f| f.to_ascii_lowercase());

        let mut sorted_methods: Vec<PmMethod> = c
            .methods_order
            .iter()
            .filter_map(|mk| c.methods.get(mk).cloned())
            .collect();
        sorted_methods.sort_by_key(|m| m.name.to_ascii_lowercase());

        let mut sorted_ifaces = c.implemented_interfaces_display.clone();
        sorted_ifaces.sort_by_key(|i| i.to_ascii_lowercase());

        modules.push(PmModule {
            id: c.id.clone(),
            name: c.name.clone(),
            path: c.primary_file.clone(),
            node_kind_override: Some("Type".into()),
            pm_type: Some("class".into()),
            sub_kind: Some(c.sub_kind.clone()),
            entry_sub_kind: None,
            start_line: c.start_line,
            bfs_depth: Some(depth),
            methods: sorted_methods,
            implemented_interfaces: sorted_ifaces,
            is_root_files: false,
            is_merged: false,
            is_sub_project: false,
            sub_project_id: None,
            sub_project_kind: None,
            files: sorted_files,
            line_count: c.line_count,
            entry_point_count: c.entry_point_count,
            fan_in,
            fan_out,
            instability,
            touches_data: c.touches_data,
            data_file_count: c.data_file_count,
            tier,
            tier_reason,
            cycle_group: None,
        });
    }

    let test_excluded = all_files.len() - all_files.iter().filter(|f| !f.is_test).count();
    let mut res = PmResult {
        project_id: sel.id.clone(),
        project_name: sel.name.clone(),
        project_path: sel.path.clone(),
        source_root: sel.path.replace('\\', "/").trim_end_matches('/').to_owned(),
        granularity: "class",
        modules,
        resources,
        edges,
        cycles: Vec::new(),
        test_files_excluded: test_excluded,
    };
    detect_cycles(&mut res);
    Some(res)
}

#[allow(dead_code)]
fn assign_bfs_depths(
    behavioral: &[ClassCandidate],
    active_by_id: &HashMap<String, ClassCandidate>,
    class_adj: &HashMap<String, Vec<String>>,
    class_in_deg: &HashMap<String, usize>,
) -> (HashMap<String, i32>, HashMap<String, String>) {
    let mut depth_map: HashMap<String, i32> = HashMap::new();
    let mut reason_map: HashMap<String, String> = HashMap::new();
    let mut queue: VecDeque<String> = VecDeque::new();

    let mut direct_ep: Vec<&ClassCandidate> = behavioral
        .iter()
        .filter(|c| c.entry_point_count > 0)
        .collect();
    direct_ep.sort_by(|a, b| {
        b.entry_point_count
            .cmp(&a.entry_point_count)
            .then_with(|| a.name.cmp(&b.name))
    });

    if !direct_ep.is_empty() {
        for c in &direct_ep {
            let low = c.id.to_ascii_lowercase();
            depth_map.insert(low.clone(), 1);
            reason_map.insert(
                low.clone(),
                format!(
                    "Direct handler for {} entrypoint/endpoint(s) (BFS Depth 1)",
                    c.entry_point_count
                ),
            );
            queue.push_back(low);
        }
    } else {
        let mut ext_roots: Vec<&ClassCandidate> = behavioral
            .iter()
            .filter(|c| {
                c.external_callers_count > 0
                    && class_in_deg
                        .get(&c.id.to_ascii_lowercase())
                        .copied()
                        .unwrap_or(0)
                        == 0
            })
            .collect();
        if ext_roots.is_empty() {
            let mut ext_any: Vec<&ClassCandidate> = behavioral
                .iter()
                .filter(|c| c.external_callers_count > 0)
                .collect();
            ext_any.sort_by(|a, b| {
                let ia = class_in_deg
                    .get(&a.id.to_ascii_lowercase())
                    .copied()
                    .unwrap_or(0);
                let ib = class_in_deg
                    .get(&b.id.to_ascii_lowercase())
                    .copied()
                    .unwrap_or(0);
                ia.cmp(&ib)
                    .then_with(|| b.external_callers_count.cmp(&a.external_callers_count))
                    .then_with(|| a.name.cmp(&b.name))
            });
            ext_any.truncate((behavioral.len() / 3).max(1));
            ext_roots = ext_any;
        }
        if ext_roots.is_empty() {
            ext_roots = behavioral
                .iter()
                .filter(|c| {
                    let low = c.id.to_ascii_lowercase();
                    class_in_deg.get(&low).copied().unwrap_or(0) == 0
                        && class_adj.get(&low).is_some_and(|v| !v.is_empty())
                })
                .collect();
        }
        if ext_roots.is_empty() {
            let mut top: Vec<&ClassCandidate> = behavioral.iter().collect();
            top.sort_by(|a, b| {
                let oa = class_adj
                    .get(&a.id.to_ascii_lowercase())
                    .map_or(0, Vec::len);
                let ob = class_adj
                    .get(&b.id.to_ascii_lowercase())
                    .map_or(0, Vec::len);
                ob.cmp(&oa).then_with(|| a.name.cmp(&b.name))
            });
            top.truncate(4usize.min(behavioral.len()).max(1));
            ext_roots = top;
        }
        for c in ext_roots {
            let low = c.id.to_ascii_lowercase();
            depth_map.insert(low.clone(), 1);
            let rsn = if c.external_callers_count > 0 {
                format!(
                    "Public API class called by external projects ({} callers, BFS Depth 1)",
                    c.external_callers_count
                )
            } else {
                "Root orchestrator class (BFS Depth 1)".to_owned()
            };
            reason_map.insert(low.clone(), rsn);
            queue.push_back(low);
        }
    }

    let drain_bfs = |q: &mut VecDeque<String>,
                     dmap: &mut HashMap<String, i32>,
                     rmap: &mut HashMap<String, String>| {
        while let Some(curr_low) = q.pop_front() {
            let curr_d = dmap[&curr_low];
            let curr_name = active_by_id[&curr_low].name.clone();
            if let Some(neighbors) = class_adj.get(&curr_low) {
                for next_id in neighbors {
                    let next_low = next_id.to_ascii_lowercase();
                    if !dmap.contains_key(&next_low) {
                        let nd = curr_d + 1;
                        dmap.insert(next_low.clone(), nd);
                        rmap.insert(
                            next_low.clone(),
                            format!("Called from {curr_name} (BFS Depth {nd})"),
                        );
                        q.push_back(next_low);
                    }
                }
            }
        }
    };

    drain_bfs(&mut queue, &mut depth_map, &mut reason_map);

    let mut unvisited_roots: Vec<&ClassCandidate> = behavioral
        .iter()
        .filter(|c| {
            let low = c.id.to_ascii_lowercase();
            !depth_map.contains_key(&low)
                && class_in_deg.get(&low).copied().unwrap_or(0) == 0
                && class_adj.get(&low).is_some_and(|v| !v.is_empty())
        })
        .collect();
    unvisited_roots.sort_by(|a, b| {
        let oa = class_adj
            .get(&a.id.to_ascii_lowercase())
            .map_or(0, Vec::len);
        let ob = class_adj
            .get(&b.id.to_ascii_lowercase())
            .map_or(0, Vec::len);
        ob.cmp(&oa).then_with(|| a.name.cmp(&b.name))
    });
    let sec_start = if !direct_ep.is_empty() { 2 } else { 1 };
    for r in unvisited_roots {
        let low = r.id.to_ascii_lowercase();
        if depth_map.contains_key(&low) {
            continue;
        }
        depth_map.insert(low.clone(), sec_start);
        reason_map.insert(
            low.clone(),
            format!("Internal root orchestrator (BFS Depth {sec_start})"),
        );
        queue.push_back(low);
        drain_bfs(&mut queue, &mut depth_map, &mut reason_map);
    }

    for c in behavioral {
        let low = c.id.to_ascii_lowercase();
        if depth_map.contains_key(&low) {
            continue;
        }
        if class_in_deg.get(&low).copied().unwrap_or(0) > 0 {
            depth_map.insert(low.clone(), 3);
            reason_map.insert(low, "Shared internal class (BFS Depth 3)".into());
        } else if c.resource_link_count > 0 {
            depth_map.insert(low.clone(), 3);
            reason_map.insert(low, "Resource/data integration class (BFS Depth 3)".into());
        } else {
            depth_map.insert(low.clone(), 4);
            reason_map.insert(
                low,
                "Standalone utility / foundation class (BFS Depth 4)".into(),
            );
        }
    }

    (depth_map, reason_map)
}

fn detect_cycles(result: &mut PmResult) {
    let mod_ids: Vec<String> = result.modules.iter().map(|m| m.id.clone()).collect();
    let mut canonical_by_low: HashMap<String, String> = HashMap::new();
    let mut adj: HashMap<String, Vec<String>> = HashMap::new();
    for id in &mod_ids {
        let low = id.to_ascii_lowercase();
        canonical_by_low.insert(low.clone(), id.clone());
        adj.insert(low, Vec::new());
    }
    for e in &result.edges {
        if !e.is_resource_link
            && let Some(list) = adj.get_mut(&e.source_id.to_ascii_lowercase())
        {
            list.push(e.target_id.to_ascii_lowercase());
        }
    }

    let raw_sccs = find_tarjan_sccs_iterative(&mod_ids, &adj, &canonical_by_low);
    let mut sccs: Vec<Vec<String>> = raw_sccs
        .into_iter()
        .filter(|c| c.len() >= 2)
        .map(|mut c| {
            c.sort();
            c
        })
        .collect();
    sccs.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a[0].cmp(&b[0])));

    let mut group_of: HashMap<String, usize> = HashMap::new();
    for (i, comp) in sccs.iter().enumerate() {
        for id in comp {
            group_of.insert(id.to_ascii_lowercase(), i + 1);
        }
        result.cycles.push(comp.clone());
    }

    for m in &mut result.modules {
        if let Some(&g) = group_of.get(&m.id.to_ascii_lowercase()) {
            m.cycle_group = Some(g);
        }
    }
    for e in &mut result.edges {
        if !e.is_resource_link {
            e.is_circular = match (
                group_of.get(&e.source_id.to_ascii_lowercase()),
                group_of.get(&e.target_id.to_ascii_lowercase()),
            ) {
                (Some(&gs), Some(&gt)) => gs == gt,
                _ => false,
            };
        }
    }
}

fn find_tarjan_sccs_iterative(
    nodes: &[String],
    adj: &HashMap<String, Vec<String>>,
    canonical_by_low: &HashMap<String, String>,
) -> Vec<Vec<String>> {
    let mut index = 0usize;
    let mut indices: HashMap<String, usize> = HashMap::new();
    let mut low_link: HashMap<String, usize> = HashMap::new();
    let mut on_stack: HashSet<String> = HashSet::new();
    let mut stack: Vec<String> = Vec::new();
    let mut result: Vec<Vec<String>> = Vec::new();

    for start in nodes {
        let start_low = start.to_ascii_lowercase();
        if indices.contains_key(&start_low) {
            continue;
        }
        let mut work: Vec<(String, usize)> = vec![(start_low, 0)];
        while let Some((node, child_idx)) = work.pop() {
            if child_idx == 0 {
                indices.insert(node.clone(), index);
                low_link.insert(node.clone(), index);
                index += 1;
                stack.push(node.clone());
                on_stack.insert(node.clone());
            }
            let children = adj.get(&node).map(Vec::as_slice).unwrap_or(&[]);
            let mut descended = false;
            for (i, child) in children.iter().enumerate().skip(child_idx) {
                if !adj.contains_key(child) {
                    continue;
                }
                if !indices.contains_key(child) {
                    work.push((node.clone(), i + 1));
                    work.push((child.clone(), 0));
                    descended = true;
                    break;
                }
                if on_stack.contains(child) {
                    let c_idx = indices[child];
                    if let Some(ll) = low_link.get_mut(&node)
                        && c_idx < *ll
                    {
                        *ll = c_idx;
                    }
                }
            }
            if descended {
                continue;
            }
            if low_link[&node] == indices[&node] {
                let mut comp = Vec::new();
                while let Some(member) = stack.pop() {
                    on_stack.remove(&member);
                    let canon = canonical_by_low
                        .get(&member)
                        .cloned()
                        .unwrap_or_else(|| member.clone());
                    let done = member == node;
                    comp.push(canon);
                    if done {
                        break;
                    }
                }
                result.push(comp);
            }
            if let Some((parent, _)) = work.last() {
                let child_ll = low_link[&node];
                if let Some(pll) = low_link.get_mut(parent)
                    && child_ll < *pll
                {
                    *pll = child_ll;
                }
            }
        }
    }
    result
}

fn populate_project_map_graph(graph: &mut TopoGraph, res: &PmResult) {
    let default_mod_kind = if res.granularity == "file" {
        "File"
    } else {
        "Folder"
    };

    for m in &res.modules {
        let node_kind = m
            .node_kind_override
            .as_deref()
            .unwrap_or(default_mod_kind)
            .to_owned();
        let file_path = if m.node_kind_override.is_some() {
            Some(
                m.files
                    .first()
                    .cloned()
                    .unwrap_or_else(|| m.path.clone()),
            )
        } else if res.granularity == "file" {
            Some(m.path.clone())
        } else {
            None
        };

        let mut props = BTreeMap::new();
        props.insert(
            "pm_type".into(),
            m.pm_type
                .clone()
                .unwrap_or_else(|| "module".into()),
        );
        props.insert("path".into(), m.path.clone());
        props.insert("tier".into(), m.tier.to_string());
        props.insert("tier_label".into(), tier_label(m.tier).into());
        props.insert("tier_reason".into(), m.tier_reason.clone());
        props.insert("file_count".into(), m.files.len().to_string());
        props.insert("line_count".into(), m.line_count.to_string());
        props.insert("fan_in".into(), m.fan_in.to_string());
        props.insert("fan_out".into(), m.fan_out.to_string());
        props.insert(
            "instability".into(),
            format!("{:.2}", (m.instability * 100.0).round() / 100.0),
        );
        props.insert("entry_points".into(), m.entry_point_count.to_string());
        props.insert(
            "touches_data".into(),
            if m.touches_data { "true" } else { "false" }.into(),
        );
        props.insert("data_file_count".into(), m.data_file_count.to_string());

        let mut files_sorted = m.files.clone();
        files_sorted.sort_by_key(|f| f.to_ascii_lowercase());
        let listed_files: Vec<String> = files_sorted
            .into_iter()
            .take(MAX_LISTED_FILES)
            .map(|f| dotnet_json_str(&f))
            .collect();
        props.insert("files".into(), format!("[{}]", listed_files.join(",")));

        let sub_kind_str = m
            .sub_kind
            .clone()
            .or_else(|| m.entry_sub_kind.clone())
            .or_else(|| {
                if m.pm_type.as_deref() == Some("entrypoint") {
                    m.node_kind_override.clone()
                } else {
                    None
                }
            });
        if let Some(sk) = sub_kind_str
            && !sk.is_empty()
        {
            props.insert("sub_kind".into(), sk);
        }
        if let Some(sl) = m.start_line {
            props.insert("start_line".into(), sl.to_string());
        }
        if let Some(bd) = m.bfs_depth {
            props.insert("bfs_depth".into(), bd.to_string());
        }
        if !m.methods.is_empty() {
            props.insert("method_count".into(), m.methods.len().to_string());
            let m_items: Vec<String> = m
                .methods
                .iter()
                .take(MAX_LISTED_FILES)
                .map(|x| {
                    let p_json = match x.file_path.as_deref() {
                        Some(p) => dotnet_json_str(p),
                        None => "null".into(),
                    };
                    let l_json = match x.line {
                        Some(l) => l.to_string(),
                        None => "null".into(),
                    };
                    format!(
                        "{{\"name\":{},\"path\":{p_json},\"line\":{l_json}}}",
                        dotnet_json_str(&x.name)
                    )
                })
                .collect();
            props.insert("methods".into(), format!("[{}]", m_items.join(",")));
        }
        if !m.implemented_interfaces.is_empty() {
            let if_items: Vec<String> = m
                .implemented_interfaces
                .iter()
                .map(|i| dotnet_json_str(i))
                .collect();
            props.insert("interfaces".into(), format!("[{}]", if_items.join(",")));
        }
        if m.is_root_files {
            props.insert("is_root_files".into(), "true".into());
        }
        if m.is_merged {
            props.insert("is_merged".into(), "true".into());
        }
        if m.is_sub_project {
            props.insert("pm_type".into(), "subproject".into());
            if let Some(ref spid) = m.sub_project_id
                && !spid.is_empty()
            {
                props.insert("subproject_id".into(), spid.clone());
            }
            if let Some(ref spk) = m.sub_project_kind
                && !spk.is_empty()
            {
                props.insert("subproject_kind".into(), spk.clone());
            }
        }
        if let Some(cg) = m.cycle_group {
            props.insert("cycle_group".into(), cg.to_string());
        }

        graph.nodes.push(TopoNode {
            id: m.id.clone(),
            kind: node_kind,
            name: m.name.clone(),
            display_name: None,
            file_path,
            line_start: None,
            line_end: None,
            parent_id: None,
            props,
        });
    }

    for r in &res.resources {
        let mut props = BTreeMap::new();
        props.insert("pm_type".into(), "resource".into());
        props.insert("resource_kind".into(), r.kind.clone());
        props.insert("tier".into(), r.tier.to_string());
        props.insert("tier_label".into(), tier_label(r.tier).into());
        graph.nodes.push(TopoNode {
            id: r.id.clone(),
            kind: r.kind.clone(),
            name: r.name.clone(),
            display_name: None,
            file_path: None,
            line_start: None,
            line_end: None,
            parent_id: None,
            props,
        });
    }

    for e in &res.edges {
        let mut sorted_kinds: Vec<(&String, &usize)> = e.kinds.iter().collect();
        sorted_kinds.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
        let dominant = sorted_kinds
            .first()
            .map_or("RELATED", |(k, _)| k.as_str())
            .to_owned();

        let kinds_entries: Vec<String> = e
            .kinds_order
            .iter()
            .filter_map(|k| {
                e.kinds
                    .get(k)
                    .map(|cnt| format!("{}:{cnt}", dotnet_json_str(k)))
            })
            .collect();
        let kinds_json = format!("{{{}}}", kinds_entries.join(","));

        let sample_entries: Vec<String> = e
            .samples
            .iter()
            .map(|s| {
                let f_json = match s.from_sym.as_deref() {
                    Some(v) => dotnet_json_str(v),
                    None => "null".into(),
                };
                let t_json = match s.to_sym.as_deref() {
                    Some(v) => dotnet_json_str(v),
                    None => "null".into(),
                };
                let l_json = match s.line {
                    Some(l) => l.to_string(),
                    None => "null".into(),
                };
                format!(
                    "{{\"from\":{f_json},\"to\":{t_json},\"file\":{},\"line\":{l_json},\"kind\":{}}}",
                    dotnet_json_str(&s.file),
                    dotnet_json_str(&s.kind)
                )
            })
            .collect();
        let samples_json = format!("[{}]", sample_entries.join(","));

        let mut props = BTreeMap::new();
        props.insert("call_count".into(), e.count.to_string());
        props.insert("distinct_files".into(), e.files.len().to_string());
        props.insert("kinds".into(), kinds_json);
        props.insert("samples".into(), samples_json);
        props.insert(
            "is_circular".into(),
            if e.is_circular { "true" } else { "false" }.into(),
        );
        props.insert(
            "is_resource_link".into(),
            if e.is_resource_link { "true" } else { "false" }.into(),
        );

        graph.edges.push(TopoEdge {
            id: format!("pm:e:{}->{}", e.source_id, e.target_id),
            source: e.source_id.clone(),
            target: e.target_id.clone(),
            kind: dominant,
            category: if e.is_resource_link {
                "resource"
            } else {
                "dependency"
            }
            .into(),
            is_transitive: false,
            is_inferred: false,
            props,
        });
    }

    let non_res_edge_count = res.edges.iter().filter(|e| !e.is_resource_link).count();
    let cycles_json = format!(
        "[{}]",
        res.cycles
            .iter()
            .map(|c| {
                format!(
                    "[{}]",
                    c.iter()
                        .map(|id| dotnet_json_str(id))
                        .collect::<Vec<_>>()
                        .join(",")
                )
            })
            .collect::<Vec<_>>()
            .join(",")
    );

    graph
        .metadata
        .insert("project_id".into(), res.project_id.clone());
    graph
        .metadata
        .insert("project_name".into(), res.project_name.clone());
    graph
        .metadata
        .insert("project_path".into(), res.project_path.clone());
    graph
        .metadata
        .insert("source_root".into(), res.source_root.clone());
    graph
        .metadata
        .insert("granularity".into(), res.granularity.into());
    graph
        .metadata
        .insert("module_count".into(), res.modules.len().to_string());
    graph
        .metadata
        .insert("resource_count".into(), res.resources.len().to_string());
    graph
        .metadata
        .insert("edge_count".into(), non_res_edge_count.to_string());
    graph
        .metadata
        .insert("cycle_count".into(), res.cycles.len().to_string());
    graph.metadata.insert("cycles".into(), cycles_json);
    graph.metadata.insert(
        "test_files_excluded".into(),
        res.test_files_excluded.to_string(),
    );
    graph
        .metadata
        .insert("tiers".into(), PROJECT_MAP_TIERS_DOTNET_JSON.into());
}

fn tier_label(tier: i32) -> &'static str {
    match tier {
        0 => "EntryPoints & Endpoints",
        1 => "Classes — Orbit 1",
        2 => "Classes — Orbit 2",
        3 => "Classes — Orbit 3",
        4 => "Classes — Orbit 4+",
        5 => "Transports, Buses & Libraries",
        6 => "Databases & Storage",
        _ => "Classes — Orbit 2",
    }
}

fn canonicalize_type_kind(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "class" => "class",
        "interface" => "interface",
        "struct" => "struct",
        "record" => "record",
        "enum" => "enum",
        "delegate" => "delegate",
        "type" | "typealias" | "type_alias" => "type",
        "module" => "module",
        "trait" => "trait",
        "union" => "union",
        "object" => "object",
        "annotation" => "annotation",
        "protocol" => "protocol",
        "component" => "component",
        "namespace" => "namespace",
        "dependency" => "dependency",
        _ => "class",
    }
}

fn canonicalize_entry_point_type(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "main" => "main",
        "main-method" | "mainmethod" => "main-method",
        "top-level" | "toplevel" => "top-level",
        "script-main" | "scriptmain" => "script-main",
        "bundle-entry" | "bundleentry" => "bundle-entry",
        "worker-entry" | "workerentry" => "worker-entry",
        "cli-entry" | "clientry" => "cli-entry",
        "serverless-handler" | "serverlesshandler" | "lambda" => "serverless-handler",
        "web-host" | "webhost" => "web-host",
        "test-runner" | "testrunner" => "test-runner",
        "hosted-service" | "hostedservice" => "hosted-service",
        "package-export" | "packageexport" => "package-export",
        "lifecycle-hook" | "lifecyclehook" => "lifecycle-hook",
        "build-hook" | "buildhook" => "build-hook",
        "folder-open-task" | "folderopentask" => "folder-open-task",
        "grpc" => "grpc",
        "queue-listener" | "queuelistener" => "queue-listener",
        "cron" => "cron",
        "activity" => "activity",
        "provider" => "provider",
        "channel" => "channel",
        "receiver" | "broadcastreceiver" => "receiver",
        "service" => "service",
        "cli" => "cli",
        "worker" => "worker",
        "http" => "http",
        "ws" | "websocket" => "ws",
        "graphql" => "graphql",
        "scheduled-job" | "scheduledjob" => "scheduled-job",
        "ui-mount" | "uimount" => "ui-mount",
        "app" | "application" => "app",
        "react" => "React",
        "vue" => "Vue",
        "angular" => "Angular",
        "svelte" => "Svelte",
        "vite" => "Vite",
        "nextjs" | "next" => "NextJs",
        "nuxt" => "Nuxt",
        "remix" => "Remix",
        "astro" => "Astro",
        "electron" => "Electron",
        "subprocess" => "subprocess",
        "test" => "test",
        "benchmark" => "benchmark",
        "migration" => "migration",
        _ => "main",
    }
}

fn compute_query_prefix(raw_project_path: &str, relevant_files: &[String]) -> String {
    let mut clean_path = raw_project_path.replace('\\', "/");
    clean_path = clean_path.trim_matches('/').to_owned();
    if clean_path == "." {
        clean_path.clear();
    }
    if relevant_files.is_empty() {
        return if clean_path.is_empty() {
            String::new()
        } else {
            format!("{clean_path}/")
        };
    }
    if !clean_path.is_empty() {
        let proj_prefix = format!("{clean_path}/");
        let p_low = proj_prefix.to_ascii_lowercase();
        if relevant_files.iter().all(|f| {
            f.replace('\\', "/")
                .trim_start_matches('/')
                .to_ascii_lowercase()
                .starts_with(&p_low)
        }) {
            return proj_prefix;
        }
    }

    let mut common_dir: Option<String> = None;
    for file in relevant_files {
        let norm = file.replace('\\', "/");
        let norm = norm.trim_start_matches('/');
        let dir = match norm.rfind('/') {
            Some(pos) if pos > 0 => &norm[..=pos],
            _ => "",
        };
        match common_dir {
            None => common_dir = Some(dir.to_owned()),
            Some(ref mut cd) => {
                let cb = cd.as_bytes();
                let db = dir.as_bytes();
                let min_len = cb.len().min(db.len());
                let mut last_slash: Option<usize> = None;
                for i in 0..min_len {
                    if !cb[i].eq_ignore_ascii_case(&db[i]) {
                        break;
                    }
                    if cb[i] == b'/' {
                        last_slash = Some(i);
                    }
                }
                match last_slash {
                    Some(pos) => cd.truncate(pos + 1),
                    None => cd.clear(),
                }
            }
        }
        if common_dir.as_ref().is_some_and(String::is_empty) {
            break;
        }
    }
    common_dir.unwrap_or_default()
}

fn resolve_symbol_file_path(
    primary_path: &str,
    alt_path: &str,
    prefix: &str,
    _proj_files: &[String],
    proj_file_map: &HashMap<String, String>,
) -> String {
    let norm_p = normalize_to_project_path(primary_path, prefix);
    let norm_a = normalize_to_project_path(alt_path, prefix);

    if !proj_file_map.is_empty() {
        if !norm_p.is_empty()
            && let Some(c) = proj_file_map.get(&norm_p.to_ascii_lowercase())
        {
            return c.clone();
        }
        if !norm_a.is_empty()
            && let Some(c) = proj_file_map.get(&norm_a.to_ascii_lowercase())
        {
            return c.clone();
        }
        if !norm_p.is_empty() {
            let np_low = norm_p.to_ascii_lowercase();
            let mut rest = np_low.as_str();
            while let Some((_, tail)) = rest.split_once('/') {
                if let Some(c) = proj_file_map.get(tail) {
                    return c.clone();
                }
                rest = tail;
            }
        }
        if !norm_a.is_empty() {
            let na_low = norm_a.to_ascii_lowercase();
            let mut rest = na_low.as_str();
            while let Some((_, tail)) = rest.split_once('/') {
                if let Some(c) = proj_file_map.get(tail) {
                    return c.clone();
                }
                rest = tail;
            }
        }
        if !prefix.is_empty() {
            let pre_low = prefix.to_ascii_lowercase();
            if norm_p.to_ascii_lowercase().starts_with(&pre_low) {
                return norm_p;
            }
            if norm_a.to_ascii_lowercase().starts_with(&pre_low) {
                return norm_a;
            }
        }
        if !norm_p.is_empty() {
            return norm_p;
        }
        if !norm_a.is_empty() {
            return norm_a;
        }
        return String::new();
    }

    if !norm_p.is_empty() && norm_p.contains('/') {
        return norm_p;
    }
    if !norm_a.is_empty() && norm_a.contains('/') {
        return norm_a;
    }
    if !norm_p.is_empty() {
        norm_p
    } else {
        norm_a
    }
}

fn normalize_to_project_path(raw: &str, prefix: &str) -> String {
    if raw.trim().is_empty() {
        return String::new();
    }
    let norm = raw.replace('\\', "/");
    let norm = norm.trim_start_matches('/');
    if prefix.is_empty()
        || norm
            .to_ascii_lowercase()
            .starts_with(&prefix.to_ascii_lowercase())
    {
        return norm.to_owned();
    }
    let slash_pre = format!("/{}", prefix.to_ascii_lowercase());
    if let Some(idx) = norm.to_ascii_lowercase().find(&slash_pre) {
        return norm[idx + 1..].to_owned();
    }
    norm.to_owned()
}

fn is_build_tool_script(path: &str) -> bool {
    let norm = path.replace('\\', "/");
    let norm = norm.trim_matches('/');
    if norm.is_empty() {
        return false;
    }
    let fname = norm.rsplit('/').next().unwrap_or(norm);
    BUILD_TOOL_SCRIPTS
        .iter()
        .any(|s| s.eq_ignore_ascii_case(fname))
}

fn is_ignored_pm_file(path: &str) -> bool {
    let norm = path.replace('\\', "/");
    let norm = norm.trim_matches('/');
    if norm.is_empty() {
        return true;
    }
    let segs: Vec<&str> = norm.split('/').collect();
    let fname = segs[segs.len() - 1];

    if BOILERPLATE_FILES
        .iter()
        .any(|s| s.eq_ignore_ascii_case(fname))
        || BUILD_TOOL_SCRIPTS
            .iter()
            .any(|s| s.eq_ignore_ascii_case(fname))
    {
        return true;
    }
    let fl = fname.to_ascii_lowercase();
    if fl.ends_with(".designer.cs")
        || fl.ends_with("modelsnapshot.cs")
        || fl.ends_with(".g.cs")
        || fl.ends_with(".generated.cs")
        || fl.ends_with(".d.ts")
    {
        return true;
    }
    if let Some(dot) = fname.rfind('.') {
        let ext = &fname[dot..];
        if NON_CODE_EXTENSIONS
            .iter()
            .any(|e| e.eq_ignore_ascii_case(ext))
        {
            return true;
        }
    }
    for seg in &segs[..segs.len() - 1] {
        if GENERATED_FOLDERS
            .iter()
            .any(|gf| gf.eq_ignore_ascii_case(seg))
        {
            return true;
        }
    }
    false
}

fn derive_file_module_name<F: Fn(&str) -> bool>(file_path: &str, exists: F) -> String {
    let norm = file_path.replace('\\', "/");
    let norm = norm.trim_matches('/');
    let parts: Vec<&str> = norm.split('/').filter(|s| !s.is_empty()).collect();
    let fname = parts.last().copied().unwrap_or("module");
    let mut stem = match fname.find('.') {
        Some(dot) if dot > 0 => &fname[..dot],
        _ => fname,
    };
    let is_trans_root = |s: &str| {
        s.eq_ignore_ascii_case("src")
            || s.eq_ignore_ascii_case("source")
            || s.eq_ignore_ascii_case("sources")
    };

    if stem.eq_ignore_ascii_case("index")
        && parts.len() >= 2
        && !is_trans_root(parts[parts.len() - 2])
    {
        stem = parts[parts.len() - 2];
    }

    if parts.len() >= 2
        && (parts[parts.len() - 2].eq_ignore_ascii_case("routers")
            || parts[parts.len() - 2].eq_ignore_ascii_case("routes"))
    {
        let rq = format!("{}/{stem}", parts[parts.len() - 2]);
        if !exists(&rq) {
            return rq;
        }
    }

    if !exists(stem) {
        return stem.to_owned();
    }
    if parts.len() >= 2 && !is_trans_root(parts[parts.len() - 2]) {
        let q = format!("{}/{stem}", parts[parts.len() - 2]);
        if !exists(&q) {
            return q;
        }
    }
    if parts.len() >= 3 {
        let p2 = parts[parts.len() - 2];
        let p3 = parts[parts.len() - 3];
        let parent_pre = if is_trans_root(p2) {
            p3.to_owned()
        } else if is_trans_root(p3) {
            p2.to_owned()
        } else {
            format!("{p3}/{p2}")
        };
        let sq = format!("{parent_pre}/{stem}");
        if !exists(&sq) {
            return sq;
        }
    }
    norm.to_owned()
}

fn file_stem_without_ext(path: &str) -> &str {
    let fname = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match fname.rfind('.') {
        Some(dot) if dot > 0 => &fname[..dot],
        _ => fname,
    }
}

fn strip_generic_arity(name: &str) -> String {
    let mut s = name.trim();
    if s.is_empty() {
        return String::new();
    }
    if let Some(a) = s.find('<')
        && a > 0
    {
        s = &s[..a];
    }
    if let Some(t) = s.find('`')
        && t > 0
    {
        s = &s[..t];
    }
    s.trim().to_owned()
}

fn looks_like_interface_name(name: &str) -> bool {
    let mut chs = name.chars();
    matches!(
        (chs.next(), chs.next(), chs.next()),
        (Some('I'), Some(b), Some(c)) if b.is_uppercase() && c.is_lowercase()
    )
}

fn is_ctor_or_noise_method(name: &str) -> bool {
    let m = name.trim();
    m.is_empty()
        || matches!(m, ".ctor" | ".cctor" | "constructor" | "__init__")
        || m.starts_with('<')
}

fn extract_type_identifiers(expr: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in expr.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            cur.push(ch);
        } else if !cur.is_empty() {
            if cur.len() >= 2 && cur.chars().next().is_some_and(char::is_uppercase) {
                out.push(cur.clone());
            }
            cur.clear();
        }
    }
    if cur.len() >= 2 && cur.chars().next().is_some_and(char::is_uppercase) {
        out.push(cur);
    }
    out
}

fn dotnet_json_str(s: &str) -> String {
    crate::ontology_api::dotnet_json_str(s)
}

fn val_str(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

fn val_bool(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(Value::String(s)) => s.eq_ignore_ascii_case("true") || s == "1",
        _ => false,
    }
}

fn val_i64(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Number(n)) => n.as_i64(),
        Some(Value::String(s)) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}
