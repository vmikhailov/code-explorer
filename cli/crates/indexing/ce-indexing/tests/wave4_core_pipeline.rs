//! Wave 4 comprehensive tests for core `ce-indexing` components:
//! - `WorkGraph` handles, `rename_node_id`, `merge_and_tombstone`, `compact_dense`, `ScanProfile`
//! - `OwnershipIndex` deepest-directory matching & aggregator exclusion
//! - `project_resolver::resolve_projects_into_graph` (CPM, ancestor props, `packages.config`,
//!   `wrangler.toml` JS-only merge, duplicate/placeholder names, `tsconfig` `path:`, dev deps,
//!   `$(SolutionDir)` macro expansion)
//! - `extract::extract_layer3_from_uast` (cyclomatic complexity, scopes, `has_empty_catch`,
//!   `string_match_arms` / `string_literal_count`, `preseed_module_consts` + `is_exported`
//!   preservation on object & route-array consts, `resolve_local_calls` private visibility guard,
//!   string evaluation, modifiers/parameters/decorators)
//! - `pipeline` subtree scan + `hydrate_non_subtree_graph` (EdgeData preservation & file pruning)
//!   and `.ce/detectors/*.yaml` `config_fingerprint` invalidation.

#[path = "fixtures/harness.rs"]
mod harness;

use std::collections::BTreeMap;

use ce_indexing::extract::{Layer3ExtractInput, extract_layer3_from_uast};
use ce_indexing::graph::compact::compact_for_persistence;
use ce_indexing::ids;
use ce_indexing::ownership::{OwnershipIndex, ResolvedProject};
use ce_indexing::project_resolver::resolve_projects_into_graph;
use ce_indexing::snapshot::{
    LocalNodeIdx, ManifestDependency, ManifestKind, ManifestProjectRef, ManifestSnapshot,
    ParsedManifestData,
};
use ce_indexing::{
    IndexOptions, IndexerV2, LanguageSemantics, ScanProfile, WorkGraph,
};
use ce_ontology::{
    CallEdgeProps, EdgeData, EndpointProps, EndpointVerb, FunctionProps, GraphNode, NodeData,
    NodeKind, RelationshipKind, ScopeKind,
};
use ce_parser_sdk::ParserId;
use ce_storage::GraphStore;
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, CollectionSyntaxKind, ControlFlowKind, FunctionSyntaxKind,
    IdentifierRole, LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange,
    SourceSlice, SyntaxListKind, SyntaxModifiers, TextSpan, TypeSyntaxKind, UastArena,
};

// ============================================================================
// 1. WorkGraph: handles, rename, merge_and_tombstone, compact_dense, ScanProfile
// ============================================================================

#[test]
fn workgraph_add_or_get_is_idempotent_and_rename_detects_collisions() {
    let mut g = WorkGraph::new();
    let (a, ins_a) = g.add_node_or_get(GraphNode::new(
        "ep:api:GET:/orders",
        "GET /orders",
        NodeData::Endpoint(EndpointProps {
            http_method: EndpointVerb::Get,
            route: "/orders".to_owned(),
            ..Default::default()
        }),
    ));
    let (a2, ins_a2) = g.add_node_or_get(GraphNode::new(
        "ep:api:GET:/orders",
        "GET /orders",
        NodeData::Endpoint(EndpointProps::default()),
    ));
    assert!(ins_a);
    assert!(!ins_a2);
    assert_eq!(a, a2);

    let (b, _) = g.add_node_or_get(GraphNode::new(
        "ep:api:GET:/v1/orders",
        "GET /v1/orders",
        NodeData::Endpoint(EndpointProps {
            http_method: EndpointVerb::Get,
            route: "/v1/orders".to_owned(),
            ..Default::default()
        }),
    ));

    // Renaming `a` to an already occupied ID `b` must fail without corrupting lookup tables.
    assert!(!g.rename_node_id(a, "ep:api:GET:/v1/orders".to_owned()));
    assert_eq!(g.get_by_id("ep:api:GET:/orders"), Some(a));
    assert_eq!(g.get_by_id("ep:api:GET:/v1/orders"), Some(b));

    // Renaming to a free ID succeeds in O(1) and updates lookup.
    assert!(g.rename_node_id(a, "ep:api:GET:/v2/orders".to_owned()));
    assert_eq!(g.get_by_id("ep:api:GET:/orders"), None);
    assert_eq!(g.get_by_id("ep:api:GET:/v2/orders"), Some(a));
}

#[test]
fn workgraph_merge_and_tombstone_rewires_edges_deduplicates_and_drops_self_loops() {
    let mut g = WorkGraph::new();
    let (caller, _) = g.add_node_or_get(GraphNode::new(
        "fn:caller",
        "caller",
        NodeData::Function(FunctionProps::default()),
    ));
    let (dup, _) = g.add_node_or_get(GraphNode::new(
        "q:dup",
        "SELECT 1",
        NodeData::Query(ce_ontology::QueryProps::default()),
    ));
    let (canon, _) = g.add_node_or_get(GraphNode::new(
        "q:canon",
        "SELECT 1",
        NodeData::Query(ce_ontology::QueryProps::default()),
    ));
    let (tbl, _) = g.add_node_or_get(GraphNode::new(
        "tbl:orders",
        "orders",
        NodeData::Table(ce_ontology::TableProps::default()),
    ));

    // Both `dup` and `canon` receive `Calls` from `caller`, `dup` reads `tbl`, and `dup -> canon` exists.
    g.add_edge(caller, dup, RelationshipKind::Calls, EdgeData::None);
    g.add_edge(caller, canon, RelationshipKind::Calls, EdgeData::None);
    g.add_edge(dup, tbl, RelationshipKind::ReadsFrom, EdgeData::None);
    g.add_edge(dup, canon, RelationshipKind::DependsOn, EdgeData::None);

    assert!(g.merge_and_tombstone(dup, canon));
    assert!(!g.is_alive(dup));
    assert_eq!(g.get_by_id("q:dup"), None);
    assert!(g.is_alive(canon));

    // `dup -> tbl` must be rewired to `canon -> tbl`.
    assert!(
        g.out_edges(canon)
            .any(|e| e.kind == RelationshipKind::ReadsFrom && e.to == tbl)
    );
    // `dup -> canon` would become self-loop `canon -> canon` and must be suppressed.
    assert!(
        !g.out_edges(canon).any(|e| e.to == canon),
        "merge_and_tombstone must not produce self-loops"
    );
    // Duplicate `caller -> canon` `Calls` edge must be deduplicated to exactly 1.
    let call_count = g
        .out_edges(caller)
        .filter(|e| e.kind == RelationshipKind::Calls && e.to == canon)
        .count();
    assert_eq!(call_count, 1);
}

#[test]
fn workgraph_compact_dense_omits_tombstones_and_preserves_edge_data() {
    let mut g = WorkGraph::new();
    let (f1, _) = g.add_node_or_get(GraphNode::new(
        "fn:a",
        "a",
        NodeData::Function(FunctionProps::default()),
    ));
    let (dead, _) = g.add_node_or_get(GraphNode::new(
        "fn:dead",
        "dead",
        NodeData::Function(FunctionProps::default()),
    ));
    let (f2, _) = g.add_node_or_get(GraphNode::new(
        "fn:b",
        "b",
        NodeData::Function(FunctionProps::default()),
    ));
    g.add_edge(
        f1,
        f2,
        RelationshipKind::Calls,
        EdgeData::Call(CallEdgeProps {
            line: Some(42),
            col: Some(7),
            in_loop: true,
            ..Default::default()
        }),
    );
    g.add_edge(f1, dead, RelationshipKind::Calls, EdgeData::None);
    assert!(g.tombstone_node(dead));

    let compacted = compact_for_persistence(&g, ScanProfile::Full).expect("compact full");
    assert_eq!(compacted.nodes.len(), 2, "tombstoned node must be omitted");
    assert_eq!(compacted.edges.len(), 1, "edge to tombstoned node must be omitted");
    let props_json = compacted.edges[0]
        .properties_json
        .as_deref()
        .expect("compacted edge must retain EdgeData properties");
    assert!(
        props_json.contains("\"line\":42") && props_json.contains("\"in_loop\":true"),
        "compacted edge must retain EdgeData: {props_json}"
    );
}

#[test]
fn workgraph_arch_profile_filters_fine_grained_nodes_and_incident_edges() {
    let mut g = WorkGraph::new();
    let (fn_idx, _) = g.add_node_or_get(GraphNode::new(
        "fn:main",
        "main",
        NodeData::Function(FunctionProps::default()),
    ));
    let (scope_idx, _) = g.add_node_or_get(GraphNode::new(
        "scope:1",
        "loop",
        NodeData::Scope(ce_ontology::ScopeProps {
            kind: ScopeKind::Loop,
            ..Default::default()
        }),
    ));
    let (lit_idx, _) = g.add_node_or_get(GraphNode::new(
        "lit:1",
        "hello",
        NodeData::CallLiteral(ce_ontology::CallLiteralProps::default()),
    ));
    let (arg_idx, _) = g.add_node_or_get(GraphNode::new(
        "arg:1",
        "x",
        NodeData::CallArgument(ce_ontology::CallArgumentProps::default()),
    ));
    g.add_edge(fn_idx, scope_idx, RelationshipKind::Contains, EdgeData::None);
    g.add_edge(fn_idx, lit_idx, RelationshipKind::PassesLiteral, EdgeData::None);
    g.add_edge(fn_idx, arg_idx, RelationshipKind::PassesArgument, EdgeData::None);

    let full = compact_for_persistence(&g, ScanProfile::Full).expect("compact full");
    assert_eq!(full.nodes.len(), 4);
    assert_eq!(full.edges.len(), 3);

    let arch = compact_for_persistence(&g, ScanProfile::Arch).expect("compact arch");
    assert_eq!(arch.nodes.len(), 1, "Arch profile keeps only Function");
    assert_eq!(arch.edges.len(), 0, "edges to filtered fine-grained nodes dropped");
}

// ============================================================================
// 2. OwnershipIndex: deepest directory matching & aggregator exclusion
// ============================================================================

fn make_resolved_proj(id: &str, name: &str, rel_dir: &str, is_aggregator: bool) -> ResolvedProject {
    ResolvedProject {
        id: id.to_owned(),
        name: name.to_owned(),
        rel_dir: rel_dir.to_owned(),
        manifest_path: if rel_dir.is_empty() {
            "manifest".to_owned()
        } else {
            format!("{rel_dir}/manifest")
        },
        ecosystem: "dotnet".to_owned(),
        project_type: "library".to_owned(),
        role: NodeKind::Library,
        is_test: false,
        is_aggregator,
        parser_id: ParserId("dotnet.csproj"),
        package_name: None,
        package_version: None,
        target_framework: None,
        packages: vec!["zpkg".to_owned(), "apkg".to_owned(), "apkg".to_owned()],
        produced_packages: Vec::new(),
        graph_node: None,
        syntax_node: None,
        semantic_node: None,
    }
}

#[test]
fn ownership_index_picks_deepest_non_aggregator_project_and_dedups_packages() {
    let idx = OwnershipIndex::build(vec![
        make_resolved_proj("p:root-agg", "RootSln", "", true),
        make_resolved_proj("p:api", "Api", "src/Api", false),
        make_resolved_proj("p:ui", "ClientApp", "src/Api/ClientApp", false),
        make_resolved_proj("p:ui-agg", "ClientAppAgg", "src/Api/ClientApp", true),
    ]);

    assert_eq!(
        idx.owner_of("src/Api/ClientApp/src/App.tsx").map(|(_, p)| p.name.as_str()),
        Some("ClientApp")
    );
    assert_eq!(
        idx.owner_of("src/Api/Controllers/OrdersController.cs").map(|(_, p)| p.name.as_str()),
        Some("Api")
    );
    // Root only has an aggregator, so top-level files remain unowned (`None`).
    assert!(idx.owner_of("README.md").is_none());
    assert!(idx.owner_of("scripts/deploy.sh").is_none());

    // Packages must be sorted and deduplicated during build.
    let (_, api) = idx.owner_of("src/Api/Program.cs").expect("api owner");
    assert_eq!(api.packages, vec!["apkg", "zpkg"]);
}

#[test]
fn ownership_index_supports_root_concrete_project_fallback() {
    let idx = OwnershipIndex::build(vec![
        make_resolved_proj("p:root", "Monolith", "", false),
        make_resolved_proj("p:sub", "Worker", "workers/email", false),
    ]);

    assert_eq!(idx.owner_of("main.rs").map(|(_, p)| p.name.as_str()), Some("Monolith"));
    assert_eq!(
        idx.owner_of("lib/shared/util.rs").map(|(_, p)| p.name.as_str()),
        Some("Monolith")
    );
    assert_eq!(
        idx.owner_of("workers/email/handler.rs").map(|(_, p)| p.name.as_str()),
        Some("Worker")
    );
}

// ============================================================================
// 3. project_resolver::resolve_projects_into_graph
// ============================================================================

fn empty_graph_with_ws() -> (WorkGraph, ce_indexing::NodeIdx, ce_indexing::NodeIdx) {
    let mut g = WorkGraph::new();
    let (ws_idx, _) = g.add_node_or_get(GraphNode::new(
        ids::WORKSPACE_ID,
        "demo-repo",
        NodeData::Workspace(ce_ontology::WorkspaceProps::default()),
    ));
    let (ps_idx, _) = g.add_node_or_get(GraphNode::new(
        ids::PROJECTS_STRUCT_ID,
        "Projects",
        NodeData::ProjectsStructure,
    ));
    (g, ps_idx, ws_idx)
}

fn manifest_snap(
    parser_id: &str,
    rel_path: &str,
    rel_dir: &str,
    declarations: Vec<ParsedManifestData>,
) -> ManifestSnapshot {
    ManifestSnapshot {
        parser_id: parser_id.to_owned(),
        rel_path: rel_path.to_owned(),
        rel_dir: rel_dir.to_owned(),
        content_hash: "h".to_owned(),
        declarations,
    }
}

fn project_decl(name: &str, ecosystem: &str, project_type: &str) -> ParsedManifestData {
    ParsedManifestData {
        kind: ManifestKind::Project,
        name: name.to_owned(),
        package_name: None,
        ecosystem: ecosystem.to_owned(),
        project_type: project_type.to_owned(),
        role: NodeKind::Library,
        is_test: false,
        is_aggregator: false,
        extends: None,
        dependencies: Vec::new(),
        project_refs: Vec::new(),
        properties: Vec::new(),
        excluded_paths: Vec::new(),
    }
}

#[test]
fn project_resolver_inherits_cpm_versions_with_catalog_root_and_ancestor_props() {
    let (mut g, ps_idx, ws_idx) = empty_graph_with_ws();

    // `gradle/libs.versions.toml` with `catalog_root = ".."` applies at workspace root `""`.
    let mut catalog = project_decl("libs", "jvm", "gradle");
    catalog.kind = ManifestKind::PropertySheet;
    catalog.properties.push(("catalog_root".to_owned(), "..".to_owned()));
    catalog.dependencies.push(ManifestDependency {
        name: "org.slf4j:slf4j-api".to_owned(),
        version: Some("2.0.12".to_owned()),
        scope: None,
        is_dev_or_test: false,
        is_workspace_inherited: false,
    });

    // `Directory.Build.props` at root sets `TargetFramework` for dotnet projects.
    let mut build_props = project_decl("Directory.Build.props", "dotnet", "msbuild");
    build_props.kind = ManifestKind::PropertySheet;
    build_props
        .properties
        .push(("TargetFramework".to_owned(), "net9.0".to_owned()));

    let mut jvm_app = project_decl("billing-svc", "jvm", "gradle");
    jvm_app.dependencies.push(ManifestDependency {
        name: "org.slf4j:slf4j-api".to_owned(),
        version: None,
        scope: None,
        is_dev_or_test: false,
        is_workspace_inherited: false,
    });

    let dotnet_app = project_decl("Orders.Api", "dotnet", "web");

    let snaps = vec![
        manifest_snap("jvm.gradle", "gradle/libs.versions.toml", "gradle", vec![catalog]),
        manifest_snap("dotnet.csproj", "Directory.Build.props", "", vec![build_props]),
        manifest_snap("jvm.gradle", "services/billing/build.gradle", "services/billing", vec![jvm_app]),
        manifest_snap("dotnet.csproj", "src/Orders.Api/Orders.Api.csproj", "src/Orders.Api", vec![dotnet_app]),
    ];

    let (ownership, _) = resolve_projects_into_graph(&snaps, &mut g, ps_idx, ws_idx);
    let dotnet_proj = ownership
        .projects()
        .iter()
        .find(|p| p.name == "Orders.Api")
        .expect("Orders.Api project");
    assert_eq!(dotnet_proj.target_framework.as_deref(), Some("net9.0"));

    // Inherited version must populate Package node and mark `is_workspace_inherited = true`.
    let slf4j_idx = g
        .get_by_id(&ids::package_id("jvm", "org.slf4j:slf4j-api"))
        .expect("slf4j package");
    match g.data(slf4j_idx) {
        NodeData::Package(pp) => {
            assert_eq!(pp.version.as_deref(), Some("2.0.12"));
            assert!(pp.is_workspace_inherited);
        }
        other => panic!("expected Package, got {other:?}"),
    }
}

#[test]
fn project_resolver_merges_sibling_packages_config_into_csproj() {
    let (mut g, ps_idx, ws_idx) = empty_graph_with_ws();

    let mut pkg_cfg = project_decl("packages.config", "dotnet", "nuget");
    pkg_cfg.kind = ManifestKind::PropertySheet;
    pkg_cfg.dependencies.push(ManifestDependency {
        name: "Dapper".to_owned(),
        version: Some("2.1.35".to_owned()),
        scope: None,
        is_dev_or_test: false,
        is_workspace_inherited: false,
    });

    let csproj = project_decl("LegacyApi", "dotnet", "web");
    let snaps = vec![
        manifest_snap("dotnet.csproj", "src/Legacy/packages.config", "src/Legacy", vec![pkg_cfg]),
        manifest_snap("dotnet.csproj", "src/Legacy/LegacyApi.csproj", "src/Legacy", vec![csproj]),
    ];

    let (ownership, _) = resolve_projects_into_graph(&snaps, &mut g, ps_idx, ws_idx);
    let legacy = ownership
        .projects()
        .iter()
        .find(|p| p.name == "LegacyApi")
        .expect("LegacyApi");
    assert!(legacy.packages.contains(&"dapper".to_owned()));
    let dapper_id = ids::package_id("dotnet", "Dapper");
    assert!(g.get_by_id(&dapper_id).is_some(), "Dapper package must be materialized");
}

#[test]
fn project_resolver_wrangler_merges_into_sibling_js_but_never_clobbers_rust() {
    let (mut g, ps_idx, ws_idx) = empty_graph_with_ws();

    // Case A: JS `package.json` + `wrangler.toml` in same folder `edge-worker` -> merges Worker role.
    let js_pkg = project_decl("edge-worker", "js", "javascript");
    let mut wrangler_js = project_decl("edge-worker", "js", "cloudflare-worker");
    wrangler_js.role = NodeKind::Worker;

    // Case B: Rust `Cargo.toml` + `wrangler.toml` in same folder `hybrid-crate` -> Rust stays untouched!
    let rust_crate = project_decl("hybrid-crate", "rust", "rust-lib");
    let mut wrangler_rs = project_decl("hybrid-edge", "js", "cloudflare-worker");
    wrangler_rs.role = NodeKind::Worker;

    let snaps = vec![
        manifest_snap("js.npm", "edge-worker/package.json", "edge-worker", vec![js_pkg]),
        manifest_snap("js.wrangler", "edge-worker/wrangler.toml", "edge-worker", vec![wrangler_js]),
        manifest_snap("rust.cargo", "hybrid-crate/Cargo.toml", "hybrid-crate", vec![rust_crate]),
        manifest_snap("js.wrangler", "hybrid-crate/wrangler.toml", "hybrid-crate", vec![wrangler_rs]),
    ];

    let (ownership, _) = resolve_projects_into_graph(&snaps, &mut g, ps_idx, ws_idx);
    let edge = ownership
        .projects()
        .iter()
        .find(|p| p.rel_dir == "edge-worker")
        .expect("edge-worker");
    let edge_node = edge.graph_node.expect("edge graph node");
    match g.data(edge_node) {
        NodeData::Project(pp) => {
            assert_eq!(pp.role, "Worker", "wrangler.toml must merge Worker role onto sibling JS project");
            assert_eq!(pp.project_type, "cloudflare-worker");
        }
        other => panic!("expected Project, got {other:?}"),
    }

    let rust_p = ownership
        .projects()
        .iter()
        .find(|p| p.ecosystem == "rust" && p.rel_dir == "hybrid-crate")
        .expect("hybrid-crate rust project");
    let rust_node = rust_p.graph_node.expect("rust graph node");
    match g.data(rust_node) {
        NodeData::Project(pp) => {
            assert_eq!(pp.ecosystem, "rust");
            assert_eq!(pp.project_type, "rust-lib", "wrangler.toml must NOT clobber sibling Rust project");
            assert_ne!(pp.role, "Worker");
        }
        other => panic!("expected Project, got {other:?}"),
    }
}

#[test]
fn project_resolver_disambiguates_duplicate_names_and_links_tsconfig_paths_and_solution_dir() {
    let (mut g, ps_idx, ws_idx) = empty_graph_with_ws();

    // Two JS services with copied template name `"starter"` -> disambiguated by folder leaf.
    let mut svc_a = project_decl("starter", "js", "typescript");
    svc_a
        .properties
        .push(("path:@shared/*".to_owned(), "../../shared/src/*".to_owned()));
    let svc_b = project_decl("starter", "js", "typescript");
    let shared = project_decl("shared", "js", "typescript");

    // Solution aggregator at `""` + two C# projects referencing each other via `$(SolutionDir)`.
    let mut sln = project_decl("Demo", "dotnet", "solution");
    sln.kind = ManifestKind::Workspace;
    sln.is_aggregator = true;

    let core_cs = project_decl("Core", "dotnet", "library");
    let mut api_cs = project_decl("Api", "dotnet", "web");
    api_cs.project_refs.push(ManifestProjectRef {
        target_path: "$(SolutionDir)Core/Core.csproj".to_owned(),
        alias: None,
        is_workspace_member: false,
    });

    let snaps = vec![
        manifest_snap("js.npm", "services/billing/package.json", "services/billing", vec![svc_a]),
        manifest_snap("js.npm", "services/shipping/package.json", "services/shipping", vec![svc_b]),
        manifest_snap("js.npm", "shared/package.json", "shared", vec![shared]),
        manifest_snap("dotnet.sln", "Demo.sln", "", vec![sln]),
        manifest_snap("dotnet.csproj", "Core/Core.csproj", "Core", vec![core_cs]),
        manifest_snap("dotnet.csproj", "Api/Api.csproj", "Api", vec![api_cs]),
    ];

    let (ownership, local_edges) = resolve_projects_into_graph(&snaps, &mut g, ps_idx, ws_idx);
    let names: Vec<&str> = ownership.projects().iter().map(|p| p.name.as_str()).collect();
    assert!(names.contains(&"billing"), "duplicate name should disambiguate to billing: {names:?}");
    assert!(names.contains(&"shipping"), "duplicate name should disambiguate to shipping: {names:?}");

    // `Api -> Core` resolved via `$(SolutionDir)` macro expansion.
    let api_idx = ownership.projects().iter().find(|p| p.name == "Api").and_then(|p| p.graph_node).expect("Api");
    let core_idx = ownership.projects().iter().find(|p| p.name == "Core").and_then(|p| p.graph_node).expect("Core");
    assert!(
        g.out_edges(api_idx)
            .any(|e| e.kind == RelationshipKind::DependsOn && e.to == core_idx),
        "$(SolutionDir) project ref must resolve Api -> Core"
    );

    // `billing -> shared` resolved via `path:@shared/*`.
    let billing_idx = ownership.projects().iter().find(|p| p.name == "billing").and_then(|p| p.graph_node).expect("billing");
    let shared_idx = ownership.projects().iter().find(|p| p.name == "shared").and_then(|p| p.graph_node).expect("shared");
    assert!(
        g.out_edges(billing_idx)
            .any(|e| e.kind == RelationshipKind::DependsOn && e.to == shared_idx),
        "tsconfig path: mapping must link billing -> shared"
    );
    assert!(local_edges >= 2);
}

#[test]
fn project_resolver_distinguishes_dev_vs_prod_local_project_deps() {
    let (mut g, ps_idx, ws_idx) = empty_graph_with_ws();

    let lib_prod = project_decl("core-lib", "js", "typescript");
    let lib_dev = project_decl("lint-tools", "js", "typescript");
    let mut app = project_decl("web-app", "js", "typescript");
    app.dependencies.push(ManifestDependency {
        name: "core-lib".to_owned(),
        version: Some("workspace:*".to_owned()),
        scope: None,
        is_dev_or_test: false,
        is_workspace_inherited: false,
    });
    app.dependencies.push(ManifestDependency {
        name: "lint-tools".to_owned(),
        version: Some("workspace:*".to_owned()),
        scope: Some("dev".to_owned()),
        is_dev_or_test: true,
        is_workspace_inherited: false,
    });

    let snaps = vec![
        manifest_snap("js.npm", "packages/core-lib/package.json", "packages/core-lib", vec![lib_prod]),
        manifest_snap("js.npm", "packages/lint-tools/package.json", "packages/lint-tools", vec![lib_dev]),
        manifest_snap("js.npm", "apps/web-app/package.json", "apps/web-app", vec![app]),
    ];

    let (ownership, _) = resolve_projects_into_graph(&snaps, &mut g, ps_idx, ws_idx);
    let app_idx = ownership.projects().iter().find(|p| p.name == "web-app").and_then(|p| p.graph_node).expect("web-app");
    let core_idx = ownership.projects().iter().find(|p| p.name == "core-lib").and_then(|p| p.graph_node).expect("core-lib");
    let lint_idx = ownership.projects().iter().find(|p| p.name == "lint-tools").and_then(|p| p.graph_node).expect("lint-tools");

    assert!(
        g.out_edges(app_idx)
            .any(|e| e.kind == RelationshipKind::DependsOn && e.to == core_idx),
        "prod local dep must emit Project -> Project DependsOn"
    );
    assert!(
        !g.out_edges(app_idx)
            .any(|e| e.kind == RelationshipKind::DependsOn && e.to == lint_idx),
        "dev local dep on non-test project must not emit direct prod Project -> Project DependsOn"
    );
}

// ============================================================================
// 4. extract.rs: complexity, scopes, catch, string_match_arms, consts, local calls
// ============================================================================

struct DummySemantics;
impl LanguageSemantics for DummySemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("test")
    }
}

fn slice_of(src: &str, needle: &str) -> SourceSlice {
    let start = src.find(needle).expect("needle present in test src");
    SourceSlice::new(start, start + needle.len())
}

fn extract_uast(arena: &UastArena, root: NodeId, src: &str, lang: &str) -> ce_indexing::snapshot::Layer3FilePayload {
    extract_layer3_from_uast(
        arena,
        root,
        &Layer3ExtractInput {
            rel_path: "sample.src",
            source: src,
            language: lang,
            project_name: Some("Demo"),
            is_test: false,
            runtime_family: 4,
            policy: ce_parser_sdk::ExtractionPolicy::CODE_DEFAULT,
        },
        &DummySemantics,
    )
}

#[test]
fn extract_computes_cyclomatic_complexity_scopes_and_empty_catch_flags() {
    let src = "fn process() { if (a) { for (x) { try { work(); } catch (e) {} } } } fn safe() { try { work(); } catch (e) { log(); } }";
    let mut arena = UastArena::with_capacity(64);
    let sp = TextSpan {
        start_line: 0,
        start_col: 0,
        end_line: 10,
        end_col: 0,
        start_byte: 0,
        end_byte: src.len() as u32,
    };

    let call_work = arena.alloc(
        sp,
        NodePayload::CallExpression {
            kind: CallSyntaxKind::Function,
            semantics: CallValueSemantics::None,
            callee: None,
            receiver: SourceSlice::EMPTY,
            method: slice_of(src, "work"),
            arguments: NodeRange::EMPTY,
        },
    );
    let try_body_kids = arena.push_children(&[call_work]);
    let try_body = arena.alloc(
        sp,
        NodePayload::BlockStatement {
            statements: try_body_kids,
            has_comment: false,
        },
    );

    // Empty catch block (`statements: EMPTY`).
    let empty_catch_body = arena.alloc(
        sp,
        NodePayload::BlockStatement {
            statements: NodeRange::EMPTY,
            has_comment: false,
        },
    );
    let empty_catch = arena.alloc(
        sp,
        NodePayload::CatchClause {
            exception_type: SourceSlice::EMPTY,
            binding: SourceSlice::EMPTY,
            body: Some(empty_catch_body),
        },
    );
    let catches1 = arena.push_children(&[empty_catch]);
    let try1 = arena.alloc(
        sp,
        NodePayload::ControlFlowStatement {
            kind: ControlFlowKind::Try,
            is_async: false,
            condition: None,
            body: Some(try_body),
            else_branch: None,
            catches: catches1,
            finally_block: None,
            children: NodeRange::EMPTY,
        },
    );
    let loop_kids = arena.push_children(&[try1]);
    let loop_body = arena.alloc(
        sp,
        NodePayload::BlockStatement {
            statements: loop_kids,
            has_comment: false,
        },
    );
    let loop_stmt = arena.alloc(
        sp,
        NodePayload::ControlFlowStatement {
            kind: ControlFlowKind::Loop,
            is_async: false,
            condition: None,
            body: Some(loop_body),
            else_branch: None,
            catches: NodeRange::EMPTY,
            finally_block: None,
            children: NodeRange::EMPTY,
        },
    );
    let if_kids = arena.push_children(&[loop_stmt]);
    let if_body = arena.alloc(
        sp,
        NodePayload::BlockStatement {
            statements: if_kids,
            has_comment: false,
        },
    );
    let if_stmt = arena.alloc(
        sp,
        NodePayload::ControlFlowStatement {
            kind: ControlFlowKind::If,
            is_async: false,
            condition: None,
            body: Some(if_body),
            else_branch: None,
            catches: NodeRange::EMPTY,
            finally_block: None,
            children: NodeRange::EMPTY,
        },
    );
    let fn1_kids = arena.push_children(&[if_stmt]);
    let fn1_body = arena.alloc(
        sp,
        NodePayload::BlockStatement {
            statements: fn1_kids,
            has_comment: false,
        },
    );
    let fn1 = arena.alloc(
        sp,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Function,
            name: slice_of(src, "process"),
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body: Some(fn1_body),
        },
    );

    // Second function with non-empty catch block.
    let call_log = arena.alloc(
        sp,
        NodePayload::CallExpression {
            kind: CallSyntaxKind::Function,
            semantics: CallValueSemantics::None,
            callee: None,
            receiver: SourceSlice::EMPTY,
            method: slice_of(src, "log"),
            arguments: NodeRange::EMPTY,
        },
    );
    let nonempty_catch_kids = arena.push_children(&[call_log]);
    let nonempty_catch_body = arena.alloc(
        sp,
        NodePayload::BlockStatement {
            statements: nonempty_catch_kids,
            has_comment: false,
        },
    );
    let nonempty_catch = arena.alloc(
        sp,
        NodePayload::CatchClause {
            exception_type: SourceSlice::EMPTY,
            binding: SourceSlice::EMPTY,
            body: Some(nonempty_catch_body),
        },
    );
    let catches2 = arena.push_children(&[nonempty_catch]);
    let try2 = arena.alloc(
        sp,
        NodePayload::ControlFlowStatement {
            kind: ControlFlowKind::Try,
            is_async: false,
            condition: None,
            body: Some(try_body),
            else_branch: None,
            catches: catches2,
            finally_block: None,
            children: NodeRange::EMPTY,
        },
    );
    let fn2_kids = arena.push_children(&[try2]);
    let fn2_body = arena.alloc(
        sp,
        NodePayload::BlockStatement {
            statements: fn2_kids,
            has_comment: false,
        },
    );
    let fn2 = arena.alloc(
        sp,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Function,
            name: slice_of(src, "safe"),
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body: Some(fn2_body),
        },
    );

    let root_kids = arena.push_children(&[fn1, fn2]);
    let root = arena.alloc(sp, NodePayload::Document { children: root_kids });
    arena.root = Some(root);

    let payload = extract_uast(&arena, root, src, "csharp");

    let proc_fn = payload
        .nodes
        .iter()
        .find_map(|n| match &n.data {
            NodeData::Function(fp) if n.name == "process" => Some(fp),
            _ => None,
        })
        .expect("process function");
    assert!(proc_fn.cyclomatic_complexity >= 4, "if + for + catch >= 4, got {}", proc_fn.cyclomatic_complexity);
    assert!(proc_fn.has_empty_catch, "empty catch must set has_empty_catch = true");

    let safe_fn = payload
        .nodes
        .iter()
        .find_map(|n| match &n.data {
            NodeData::Function(fp) if n.name == "safe" => Some(fp),
            _ => None,
        })
        .expect("safe function");
    assert!(!safe_fn.has_empty_catch, "non-empty catch must keep has_empty_catch = false");

    // Scope nodes must include Loop and Catch.
    let scope_kinds: Vec<ScopeKind> = payload
        .nodes
        .iter()
        .filter_map(|n| match &n.data {
            NodeData::Scope(s) => Some(s.kind),
            _ => None,
        })
        .collect();
    assert!(scope_kinds.contains(&ScopeKind::Loop), "expected Loop scope: {scope_kinds:?}");
    assert!(scope_kinds.contains(&ScopeKind::Catch), "expected Catch scope: {scope_kinds:?}");
}

#[test]
fn extract_counts_string_match_arms_and_member_string_literals_for_sig_gates() {
    let src = r#"const TABLE = ["alpha", "beta", "gamma", "delta"]; fn dispatch(k) { match k { "alpha" => 1, "beta" => 2, "gamma" => 3, "delta" => 4 } }"#;
    let mut arena = UastArena::with_capacity(48);
    let sp = TextSpan::default();

    let mut table_elems = Vec::new();
    let mut cases = Vec::new();
    for needle in ["\"alpha\"", "\"beta\"", "\"gamma\"", "\"delta\""] {
        let arr_lit = arena.alloc(
            sp,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_of(src, needle),
            },
        );
        table_elems.push(arr_lit);

        let lit = arena.alloc(
            sp,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_of(src, needle),
            },
        );
        cases.push(arena.alloc(
            sp,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Branch,
                is_async: false,
                condition: Some(lit),
                body: None,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children: NodeRange::EMPTY,
            },
        ));
    }
    let arr_range = arena.push_children(&table_elems);
    let arr_expr = arena.alloc(
        sp,
        NodePayload::CollectionExpression {
            kind: CollectionSyntaxKind::Array,
            elements: arr_range,
        },
    );
    let tbl_member = arena.alloc(
        sp,
        NodePayload::MemberDeclaration {
            kind: MemberSyntaxKind::Constant,
            name: slice_of(src, "TABLE"),
            modifiers: SyntaxModifiers(SyntaxModifiers::CONST.0 | SyntaxModifiers::STATIC.0),
            type_ref: None,
            initializer: Some(arr_expr),
            annotations: NodeRange::EMPTY,
        },
    );

    let cases_range = arena.push_children(&cases);
    let sw = arena.alloc(
        sp,
        NodePayload::ControlFlowStatement {
            kind: ControlFlowKind::Switch,
            is_async: false,
            condition: None,
            body: None,
            else_branch: None,
            catches: NodeRange::EMPTY,
            finally_block: None,
            children: cases_range,
        },
    );
    let body_kids = arena.push_children(&[sw]);
    let body = arena.alloc(
        sp,
        NodePayload::BlockStatement {
            statements: body_kids,
            has_comment: false,
        },
    );
    let func = arena.alloc(
        sp,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Function,
            name: slice_of(src, "dispatch"),
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body: Some(body),
        },
    );
    let root_kids = arena.push_children(&[tbl_member, func]);
    let root = arena.alloc(sp, NodePayload::Document { children: root_kids });
    arena.root = Some(root);

    let payload = extract_uast(&arena, root, src, "rust");
    let fp = payload
        .nodes
        .iter()
        .find_map(|n| match &n.data {
            NodeData::Function(fp) if n.name == "dispatch" => Some(fp),
            _ => None,
        })
        .expect("dispatch fn");
    assert_eq!(fp.string_match_arms, 4, "must count all 4 string match arms");

    let mp = payload
        .nodes
        .iter()
        .find_map(|n| match &n.data {
            NodeData::Member(mp) if n.name == "TABLE" => Some(mp),
            _ => None,
        })
        .expect("TABLE const member");
    assert_eq!(mp.string_literal_count, 4, "const array member must count all 4 string literals");
}

#[test]
fn extract_counts_raw_string_or_pattern_arms_and_matches_macro_via_uast() {
    let src = r####"
const TABLE: &[&str] = &["a", "b", "c", "d"];
fn classify(s: &str, cond: bool) -> i32 {
    match s {
        "alpha" => 1,
        r#"raw"# => 2,
        "beta" if cond => 3,
        "gamma" | "delta" => 4,
        _ => 0,
    }
}
fn check_matches(s: &str) -> bool {
    matches!(s.as_str(), "a" | "b" | "c" | "d" | "e" | "f")
}
"####;
    let mut arena = UastArena::with_capacity(64);
    let sp = TextSpan::default();

    let table_elems: Vec<NodeId> = ["\"a\"", "\"b\"", "\"c\"", "\"d\""]
        .into_iter()
        .map(|needle| {
            arena.alloc(
                sp,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value: slice_of(src, needle),
                },
            )
        })
        .collect();
    let table_range = arena.push_children(&table_elems);
    let table_arr = arena.alloc(
        sp,
        NodePayload::CollectionExpression {
            kind: CollectionSyntaxKind::Array,
            elements: table_range,
        },
    );
    let tbl_member = arena.alloc(
        sp,
        NodePayload::MemberDeclaration {
            kind: MemberSyntaxKind::Constant,
            name: slice_of(src, "TABLE"),
            modifiers: SyntaxModifiers(SyntaxModifiers::CONST.0 | SyntaxModifiers::STATIC.0),
            type_ref: None,
            initializer: Some(table_arr),
            annotations: NodeRange::EMPTY,
        },
    );

    // Arm 1: "alpha" => 1
    let pat_alpha = arena.alloc(
        sp,
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            value: slice_of(src, "\"alpha\""),
        },
    );
    let arm_alpha = arena.alloc(
        sp,
        NodePayload::ControlFlowStatement {
            kind: ControlFlowKind::Branch,
            is_async: false,
            condition: Some(pat_alpha),
            body: None,
            else_branch: None,
            catches: NodeRange::EMPTY,
            finally_block: None,
            children: NodeRange::EMPTY,
        },
    );

    // Arm 2: r#"raw"# => 2
    let pat_raw = arena.alloc(
        sp,
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::RawString,
            value: slice_of(src, "r#\"raw\"#"),
        },
    );
    let arm_raw = arena.alloc(
        sp,
        NodePayload::ControlFlowStatement {
            kind: ControlFlowKind::Branch,
            is_async: false,
            condition: Some(pat_raw),
            body: None,
            else_branch: None,
            catches: NodeRange::EMPTY,
            finally_block: None,
            children: NodeRange::EMPTY,
        },
    );

    // Arm 3: "beta" if cond => 3 (match_pattern SyntaxList containing string lit + guard ident)
    let pat_beta = arena.alloc(
        sp,
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            value: slice_of(src, "\"beta\""),
        },
    );
    let guard_cond = arena.alloc(
        sp,
        NodePayload::IdentifierExpression {
            name: slice_of(src, "cond"),
            role: IdentifierRole::Symbol,
        },
    );
    let guarded_items = arena.push_children(&[pat_beta, guard_cond]);
    let guarded_pat = arena.alloc(
        sp,
        NodePayload::SyntaxList {
            kind: SyntaxListKind::General,
            items: guarded_items,
        },
    );
    let arm_guarded = arena.alloc(
        sp,
        NodePayload::ControlFlowStatement {
            kind: ControlFlowKind::Branch,
            is_async: false,
            condition: Some(guarded_pat),
            body: None,
            else_branch: None,
            catches: NodeRange::EMPTY,
            finally_block: None,
            children: NodeRange::EMPTY,
        },
    );

    // Arm 4: "gamma" | "delta" => 4
    let pat_gamma = arena.alloc(
        sp,
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            value: slice_of(src, "\"gamma\""),
        },
    );
    let pat_delta = arena.alloc(
        sp,
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            value: slice_of(src, "\"delta\""),
        },
    );
    let or_items = arena.push_children(&[pat_gamma, pat_delta]);
    let or_pat = arena.alloc(
        sp,
        NodePayload::SyntaxList {
            kind: SyntaxListKind::General,
            items: or_items,
        },
    );
    let arm_or = arena.alloc(
        sp,
        NodePayload::ControlFlowStatement {
            kind: ControlFlowKind::Branch,
            is_async: false,
            condition: Some(or_pat),
            body: None,
            else_branch: None,
            catches: NodeRange::EMPTY,
            finally_block: None,
            children: NodeRange::EMPTY,
        },
    );

    // Arm 5: _ => 0 (non-string wildcard branch)
    let arm_wild = arena.alloc(
        sp,
        NodePayload::ControlFlowStatement {
            kind: ControlFlowKind::Branch,
            is_async: false,
            condition: None,
            body: None,
            else_branch: None,
            catches: NodeRange::EMPTY,
            finally_block: None,
            children: NodeRange::EMPTY,
        },
    );

    let cases_range = arena.push_children(&[arm_alpha, arm_raw, arm_guarded, arm_or, arm_wild]);
    let sw = arena.alloc(
        sp,
        NodePayload::ControlFlowStatement {
            kind: ControlFlowKind::Switch,
            is_async: false,
            condition: None,
            body: None,
            else_branch: None,
            catches: NodeRange::EMPTY,
            finally_block: None,
            children: cases_range,
        },
    );
    let fn1_kids = arena.push_children(&[sw]);
    let fn1_body = arena.alloc(
        sp,
        NodePayload::BlockStatement {
            statements: fn1_kids,
            has_comment: false,
        },
    );
    let fn_classify = arena.alloc(
        sp,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Function,
            name: slice_of(src, "classify"),
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body: Some(fn1_body),
        },
    );

    // Function 2: matches!(s.as_str(), "a" | "b" | "c" | "d" | "e" | "f")
    let macro_lits: Vec<NodeId> = ["\"a\"", "\"b\"", "\"c\"", "\"d\"", "\"e\"", "\"f\""]
        .into_iter()
        .map(|needle| {
            arena.alloc(
                sp,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value: slice_of(src, needle),
                },
            )
        })
        .collect();
    let macro_or_items = arena.push_children(&macro_lits);
    let macro_pat_list = arena.alloc(
        sp,
        NodePayload::SyntaxList {
            kind: SyntaxListKind::General,
            items: macro_or_items,
        },
    );
    let macro_arg = arena.alloc(
        sp,
        NodePayload::Argument {
            name: SourceSlice::EMPTY,
            expression: Some(macro_pat_list),
        },
    );
    let macro_args = arena.push_children(&[macro_arg]);
    let matches_call = arena.alloc(
        sp,
        NodePayload::CallExpression {
            kind: CallSyntaxKind::Macro,
            semantics: CallValueSemantics::None,
            callee: None,
            receiver: SourceSlice::EMPTY,
            method: slice_of(src, "matches"),
            arguments: macro_args,
        },
    );
    let fn2_kids = arena.push_children(&[matches_call]);
    let fn2_body = arena.alloc(
        sp,
        NodePayload::BlockStatement {
            statements: fn2_kids,
            has_comment: false,
        },
    );
    let fn_matches = arena.alloc(
        sp,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Function,
            name: slice_of(src, "check_matches"),
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body: Some(fn2_body),
        },
    );

    let root_kids = arena.push_children(&[tbl_member, fn_classify, fn_matches]);
    let root = arena.alloc(sp, NodePayload::Document { children: root_kids });
    arena.root = Some(root);

    let payload = extract_uast(&arena, root, src, "rust");

    let classify_fp = payload
        .nodes
        .iter()
        .find_map(|n| match &n.data {
            NodeData::Function(fp) if n.name == "classify" => Some(fp),
            _ => None,
        })
        .expect("classify fn");
    assert_eq!(classify_fp.string_match_arms, 5, "must count single, raw, guarded, and or-pattern string arms");
    assert!(
        classify_fp.cyclomatic_complexity >= 5,
        "must count match arm branches in cyclomatic complexity, got {}",
        classify_fp.cyclomatic_complexity
    );

    let matches_fp = payload
        .nodes
        .iter()
        .find_map(|n| match &n.data {
            NodeData::Function(fp) if n.name == "check_matches" => Some(fp),
            _ => None,
        })
        .expect("check_matches fn");
    assert_eq!(matches_fp.string_match_arms, 6, "matches! macro must count all 6 string patterns");

    let mp = payload
        .nodes
        .iter()
        .find_map(|n| match &n.data {
            NodeData::Member(mp) if n.name == "TABLE" => Some(mp),
            _ => None,
        })
        .expect("TABLE const member");
    assert_eq!(mp.string_literal_count, 4, "const TABLE must count 4 string literals");
}

#[test]
fn extract_preserves_is_exported_on_nested_object_and_route_array_consts_after_preseed() {
    let src = r#"export const CFG = { SUB: { PREFIX: "smart-cpa" }, ROUTES: [{ route: "SINGLE_STAGE", path: "/api/v1/stage" }] };"#;
    let mut arena = UastArena::with_capacity(48);
    let sp = TextSpan::default();

    let pref_lit = arena.alloc(
        sp,
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            value: slice_of(src, "\"smart-cpa\""),
        },
    );
    let kv_pref = arena.alloc(
        sp,
        NodePayload::KeyValueExpression {
            key: slice_of(src, "PREFIX"),
            value: Some(pref_lit),
        },
    );
    let sub_elems = arena.push_children(&[kv_pref]);
    let sub_obj = arena.alloc(
        sp,
        NodePayload::CollectionExpression {
            kind: CollectionSyntaxKind::Object,
            elements: sub_elems,
        },
    );
    let kv_sub = arena.alloc(
        sp,
        NodePayload::KeyValueExpression {
            key: slice_of(src, "SUB"),
            value: Some(sub_obj),
        },
    );

    let route_lit = arena.alloc(
        sp,
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            value: slice_of(src, "\"SINGLE_STAGE\""),
        },
    );
    let path_lit = arena.alloc(
        sp,
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            value: slice_of(src, "\"/api/v1/stage\""),
        },
    );
    let kv_r = arena.alloc(
        sp,
        NodePayload::KeyValueExpression {
            key: slice_of(src, "route"),
            value: Some(route_lit),
        },
    );
    let kv_p = arena.alloc(
        sp,
        NodePayload::KeyValueExpression {
            key: slice_of(src, "path"),
            value: Some(path_lit),
        },
    );
    let entry_elems = arena.push_children(&[kv_r, kv_p]);
    let entry_obj = arena.alloc(
        sp,
        NodePayload::CollectionExpression {
            kind: CollectionSyntaxKind::Object,
            elements: entry_elems,
        },
    );
    let arr_elems = arena.push_children(&[entry_obj]);
    let routes_arr = arena.alloc(
        sp,
        NodePayload::CollectionExpression {
            kind: CollectionSyntaxKind::Array,
            elements: arr_elems,
        },
    );
    let kv_routes = arena.alloc(
        sp,
        NodePayload::KeyValueExpression {
            key: slice_of(src, "ROUTES"),
            value: Some(routes_arr),
        },
    );

    let cfg_elems = arena.push_children(&[kv_sub, kv_routes]);
    let cfg_obj = arena.alloc(
        sp,
        NodePayload::CollectionExpression {
            kind: CollectionSyntaxKind::Object,
            elements: cfg_elems,
        },
    );
    let cfg_var = arena.alloc(
        sp,
        NodePayload::VariableDeclaration {
            name: slice_of(src, "CFG"),
            modifiers: SyntaxModifiers(SyntaxModifiers::EXPORT.0 | SyntaxModifiers::CONST.0),
            type_ref: None,
            initializer: Some(cfg_obj),
            is_global: true,
        },
    );
    let root_kids = arena.push_children(&[cfg_var]);
    let root = arena.alloc(sp, NodePayload::Document { children: root_kids });
    arena.root = Some(root);

    let payload = extract_uast(&arena, root, src, "typescript");
    assert!(
        payload
            .consts
            .iter()
            .any(|c| c.name == "CFG.SUB.PREFIX" && c.value == "smart-cpa" && c.is_exported),
        "nested exported object const must retain is_exported=true after preseed: {:?}",
        payload.consts
    );
    assert!(
        payload
            .consts
            .iter()
            .any(|c| c.name == "CFG.ROUTES.SINGLE_STAGE" && c.value == "/api/v1/stage" && c.is_exported),
        "exported route-array const must retain is_exported=true after preseed: {:?}",
        payload.consts
    );
    assert!(
        !payload.consts.iter().any(|c| c.name == "PREFIX" || c.name == "SINGLE_STAGE"),
        "bare unprefixed object keys must not be pushed directly into payload.consts: {:?}",
        payload.consts
    );
}

#[test]
fn extract_resolve_local_calls_blocks_cross_class_private_and_allows_same_class() {
    let src = "class A { private calc() {} public run() { calc(); } } class B { public log() { calc(); A.calc(); } }";
    let mut arena = UastArena::with_capacity(48);
    let sp = TextSpan::default();

    let call_calc_unqual = arena.alloc(
        sp,
        NodePayload::CallExpression {
            kind: CallSyntaxKind::Function,
            semantics: CallValueSemantics::None,
            callee: None,
            receiver: SourceSlice::EMPTY,
            method: slice_of(src, "calc"),
            arguments: NodeRange::EMPTY,
        },
    );
    let call_calc_recv = arena.alloc(
        sp,
        NodePayload::CallExpression {
            kind: CallSyntaxKind::Method,
            semantics: CallValueSemantics::None,
            callee: None,
            receiver: slice_of(src, "A"),
            method: slice_of(src, "calc"),
            arguments: NodeRange::EMPTY,
        },
    );

    let fn_calc = arena.alloc(
        sp,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Method,
            name: slice_of(src, "calc"),
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PRIVATE,
            annotations: NodeRange::EMPTY,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body: None,
        },
    );
    let run_kids = arena.push_children(&[call_calc_unqual]);
    let run_body = arena.alloc(
        sp,
        NodePayload::BlockStatement {
            statements: run_kids,
            has_comment: false,
        },
    );
    let fn_run = arena.alloc(
        sp,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Method,
            name: slice_of(src, "run"),
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body: Some(run_body),
        },
    );
    let a_members = arena.push_children(&[fn_calc, fn_run]);
    let cls_a = arena.alloc(
        sp,
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::Class,
            name: slice_of(src, "A"),
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            base_types: NodeRange::EMPTY,
            members: a_members,
        },
    );

    let log_kids = arena.push_children(&[call_calc_unqual, call_calc_recv]);
    let log_body = arena.alloc(
        sp,
        NodePayload::BlockStatement {
            statements: log_kids,
            has_comment: false,
        },
    );
    let fn_log = arena.alloc(
        sp,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Method,
            name: slice_of(src, "log"),
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body: Some(log_body),
        },
    );
    let b_members = arena.push_children(&[fn_log]);
    let cls_b = arena.alloc(
        sp,
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::Class,
            name: slice_of(src, "B"),
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            base_types: NodeRange::EMPTY,
            members: b_members,
        },
    );

    let root_kids = arena.push_children(&[cls_a, cls_b]);
    let root = arena.alloc(sp, NodePayload::Document { children: root_kids });
    arena.root = Some(root);

    let payload = extract_uast(&arena, root, src, "csharp");
    let local_idx = |name: &str| -> LocalNodeIdx {
        payload
            .nodes
            .iter()
            .position(|n| n.name == name && matches!(n.data, NodeData::Function(_)))
            .map(|i| LocalNodeIdx((i + 1) as u32))
            .expect("function present")
    };
    let calc_i = local_idx("calc");
    let run_i = local_idx("run");
    let log_i = local_idx("log");

    assert!(
        payload
            .edges
            .iter()
            .any(|e| e.from == run_i && e.to == calc_i && e.kind == RelationshipKind::Calls),
        "same-class A.run -> A.calc must resolve locally"
    );
    assert!(
        !payload
            .edges
            .iter()
            .any(|e| e.from == log_i && e.to == calc_i && e.kind == RelationshipKind::Calls),
        "cross-class B.log -> private A.calc must NEVER resolve locally"
    );
}

#[test]
fn extract_evaluates_const_string_concatenation_in_local_expressions() {
    let src = r#"const BASE = "/api"; const FULL = BASE + "/orders";"#;
    let mut arena = UastArena::with_capacity(24);
    let sp = TextSpan::default();

    let base_lit = arena.alloc(
        sp,
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            value: slice_of(src, "\"/api\""),
        },
    );
    let base_var = arena.alloc(
        sp,
        NodePayload::VariableDeclaration {
            name: slice_of(src, "BASE"),
            modifiers: SyntaxModifiers(SyntaxModifiers::EXPORT.0 | SyntaxModifiers::CONST.0),
            type_ref: None,
            initializer: Some(base_lit),
            is_global: true,
        },
    );

    let base_ref = arena.alloc(
        sp,
        NodePayload::IdentifierExpression {
            name: slice_of(src, "BASE"),
            role: IdentifierRole::Symbol,
        },
    );
    let suf_lit = arena.alloc(
        sp,
        NodePayload::LiteralExpression {
            kind: LiteralSyntaxKind::String,
            value: slice_of(src, "\"/orders\""),
        },
    );
    let bin = arena.alloc(
        sp,
        NodePayload::BinaryExpression {
            operator: slice_of(src, "+"),
            left: Some(base_ref),
            right: Some(suf_lit),
        },
    );
    let full_var = arena.alloc(
        sp,
        NodePayload::VariableDeclaration {
            name: slice_of(src, "FULL"),
            modifiers: SyntaxModifiers(SyntaxModifiers::EXPORT.0 | SyntaxModifiers::CONST.0),
            type_ref: None,
            initializer: Some(bin),
            is_global: true,
        },
    );

    let root_kids = arena.push_children(&[base_var, full_var]);
    let root = arena.alloc(sp, NodePayload::Document { children: root_kids });
    arena.root = Some(root);

    let payload = extract_uast(&arena, root, src, "typescript");
    assert!(
        payload
            .consts
            .iter()
            .any(|c| c.name == "FULL" && c.value == "/api/orders" && c.is_exported),
        "FULL must fold BASE + \"/orders\" -> \"/api/orders\": {:?}",
        payload.consts
    );
}

// ============================================================================
// 5. Pipeline: Subtree scan + hydrate_non_subtree_graph + detectors fingerprint
// ============================================================================

#[test]
fn subtree_scan_hydrates_non_subtree_graph_with_edge_data_and_prunes_deleted_subtree_files() {
    let ws = harness::TempWorkspace::new("subtree_hydrate");
    harness::seed_sample_workspace(&ws);
    let (parsers, semantics) = harness::build_registries();
    let indexer = IndexerV2::new(&parsers, &semantics);
    let db = ws.db_path("ws.db");

    // 1. Clean full workspace scan first.
    let s1 = indexer
        .scan(&IndexOptions::new(&ws.root, &db).with_clear(true).with_gitignore(false))
        .expect("full scan");
    assert!(!s1.was_noop_fast_path);

    // 2. Delete `Api/SyncJob.dcs` and modify `Api/OrdersController.dcs`, then run a SUBTREE scan on `Api/`.
    ws.remove("Api/SyncJob.dcs");
    ws.write(
        "Api/Extra.dcs",
        "ns Demo.Api\ntype HealthCheck\n  fn Ping()\n  end\nend\n",
    );

    let s2 = indexer
        .scan(
            &IndexOptions::new(&ws.root, &db)
                .with_subtree_root(ws.root.join("Api"))
                .with_gitignore(false),
        )
        .expect("subtree scan");
    assert!(!s2.was_noop_fast_path);

    let store = GraphStore::open_read_only(&db).expect("open db");
    let empty = BTreeMap::new();

    // Non-subtree `Core` nodes MUST be preserved via hydration.
    let core_fn_cnt = store
        .execute_cypher(
            "MATCH (f:Function {name: 'SaveOrder'}) WHERE f.file_path ENDS WITH 'Core/Order.dcs' RETURN count(f)",
            &empty,
        )
        .expect("query core fn")
        .rows[0][0]
        .as_i64()
        .expect("i64");
    assert_eq!(core_fn_cnt, 1, "hydrated Core function must survive subtree scan");

    // Hydrated edges outside `Api/` MUST keep their `EdgeData` properties (e.g. Dependency version on Core -> pkg or UsesDb)!
    let hydrated_dep_ver = store
        .execute_sql(
            &format!(
                "SELECT json_extract(e.properties, '$.version') FROM edges e \
                 JOIN nodes nf ON nf.nid = e.from_id \
                 JOIN nodes nt ON nt.nid = e.to_id \
                 WHERE nf.name = 'Core' AND e.kind = {} AND nt.id = 'pkg:dotnet:newtonsoft.json'",
                RelationshipKind::DependsOn.id()
            ),
            &empty,
        )
        .expect("query hydrated edge props")
        .rows;
    if !hydrated_dep_ver.is_empty() {
        assert_eq!(
            hydrated_dep_ver[0][0].as_str(),
            Some("13.0.3"),
            "hydrate_non_subtree_graph must preserve EdgeData properties instead of wiping to None"
        );
    }

    // Deleted file inside `Api/` must be pruned.
    let deleted_cnt = store
        .execute_sql("SELECT COUNT(*) FROM nodes WHERE id = 'file:Api/SyncJob.dcs'", &empty)
        .expect("query deleted file")
        .rows[0][0]
        .as_i64()
        .expect("i64");
    assert_eq!(deleted_cnt, 0, "deleted subtree file must be pruned");

    // Newly added file inside `Api/` must be present.
    let added_cnt = store
        .execute_sql("SELECT COUNT(*) FROM nodes WHERE id = 'file:Api/Extra.dcs'", &empty)
        .expect("query added file")
        .rows[0][0]
        .as_i64()
        .expect("i64");
    assert_eq!(added_cnt, 1, "new subtree file must be indexed");

    // Cross-project link `Api` -> `Core` (`OrdersController.GetOrder -> OrderService.SaveOrder`) still resolves!
    let cross_calls = store
        .execute_cypher(
            "MATCH (nf:Function)-[:CALLS]->(nt:Function) WHERE nf.file_path ENDS WITH 'OrdersController.dcs' AND nt.file_path ENDS WITH 'Core/Order.dcs' RETURN count(*)",
            &empty,
        )
        .expect("query cross-subtree call")
        .rows[0][0]
        .as_i64()
        .expect("i64");
    assert!(cross_calls >= 1, "subtree scan must preserve cross-project Calls into hydrated Core");
}

#[test]
fn detector_yaml_change_invalidates_noop_fast_path_via_config_fingerprint() {
    let ws = harness::TempWorkspace::new("detector_fp");
    harness::seed_sample_workspace(&ws);
    let (parsers, semantics) = harness::build_registries();
    let indexer = IndexerV2::new(&parsers, &semantics);
    let db = ws.db_path("det.db");

    let s1 = indexer
        .scan(&IndexOptions::new(&ws.root, &db).with_clear(true).with_gitignore(false))
        .expect("initial scan");
    assert!(!s1.was_noop_fast_path);

    let s2 = indexer
        .scan(&IndexOptions::new(&ws.root, &db).with_gitignore(false))
        .expect("noop scan");
    assert!(s2.was_noop_fast_path);

    // Add a custom detector file under `.ce/detectors/`.
    ws.write(
        ".ce/detectors/custom-broker.yaml",
        "id: custom-broker\nname: Custom Broker\n",
    );
    let s3 = indexer
        .scan(&IndexOptions::new(&ws.root, &db).with_gitignore(false))
        .expect("rescan after detector added");
    assert!(
        !s3.was_noop_fast_path,
        "adding .ce/detectors/*.yaml must invalidate config_fingerprint"
    );
}

#[test]
fn discovery_respects_max_file_size_bytes_and_extra_ignore_dirs() {
    let ws = harness::TempWorkspace::new("disc_limits");
    harness::seed_sample_workspace(&ws);
    ws.write(
        "Core/Big.dcs",
        &format!("ns Demo.Core\ntype OversizedType\nend\n// {}\n", "x".repeat(4096)),
    );
    ws.write("custom_generated/Gen.dcs", "ns Gen\ntype G\nend\n");

    let (parsers, semantics) = harness::build_registries();
    let indexer = IndexerV2::new(&parsers, &semantics);
    let db = ws.db_path("limits.db");

    let mut opts = IndexOptions::new(&ws.root, &db)
        .with_clear(true)
        .with_gitignore(false);
    opts.parsing.max_file_size_bytes = 2048;
    opts.parsing.extra_ignore_dirs = vec!["custom_generated".to_owned()];

    indexer.scan(&opts).expect("scan with limits");
    let store = GraphStore::open_read_only(&db).expect("open db");
    let empty = BTreeMap::new();

    // `max_file_size_bytes` keeps physical L1 File entry while skipping L3 AST parsing.
    let big_type_cnt = store
        .execute_sql("SELECT COUNT(*) FROM nodes WHERE name = 'OversizedType'", &empty)
        .expect("query big type")
        .rows[0][0]
        .as_i64()
        .expect("i64");
    assert_eq!(big_type_cnt, 0, "file exceeding max_file_size_bytes must not be L3-parsed");

    let gen_cnt = store
        .execute_sql("SELECT COUNT(*) FROM nodes WHERE id = 'file:custom_generated/Gen.dcs'", &empty)
        .expect("query gen")
        .rows[0][0]
        .as_i64()
        .expect("i64");
    assert_eq!(gen_cnt, 0, "directory in extra_ignore_dirs must be pruned");
}

#[test]
fn layer3_summary_emits_scanning_project_lines_in_order() {
    use std::sync::{Arc, Mutex};
    use ce_indexing::{ProgressDetail, ProgressPhase};

    let ws = harness::TempWorkspace::new("proj_progress_fmt");
    harness::seed_sample_workspace(&ws);

    let (parsers, semantics) = harness::build_registries();
    let indexer = IndexerV2::new(&parsers, &semantics);
    let db = ws.db_path("progress.db");

    let events = Arc::new(Mutex::new(Vec::new()));
    let sink_events = Arc::clone(&events);
    let opts = IndexOptions::new(&ws.root, &db)
        .with_clear(true)
        .with_gitignore(false)
        .with_progress_detail(ProgressDetail::Summary)
        .with_progress_events(Arc::new(move |ev| {
            if let Ok(mut guard) = sink_events.lock() {
                guard.push(ev.clone());
            }
        }));

    indexer.scan(&opts).expect("scan with summary progress");

    let captured = events.lock().expect("lock events");
    let l3_lines: Vec<String> = captured
        .iter()
        .filter(|e| e.phase == ProgressPhase::Layer3_4 && !e.is_phase_boundary)
        .map(|e| e.message.clone())
        .collect();

    assert!(
        !l3_lines.is_empty(),
        "Summary mode must emit Scanning project lines for every detected project"
    );
    let total = l3_lines.len();
    for (idx, line) in l3_lines.iter().enumerate() {
        let prefix = format!("Scanning project {}/{total}: ", idx + 1);
        assert!(
            line.starts_with(&prefix),
            "expected line {idx} to start with {prefix:?}, got {line:?}"
        );
        assert!(
            line.ends_with(")..."),
            "expected line {idx} to end with ')...', got {line:?}"
        );
    }
}


