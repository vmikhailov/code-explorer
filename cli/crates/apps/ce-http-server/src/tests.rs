use crate::http::{parse_query_string, percent_decode};
use crate::routes::{ServerContext, dispatch_http};
use crate::websocket::compute_accept_key;
use std::collections::HashMap;
use std::path::PathBuf;

#[test]
fn rfc6455_websocket_accept_key_matches_spec_vector() {
    // Official RFC 6455 Section 1.3 test vector.
    assert_eq!(
        compute_accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
        "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
    );
}

#[test]
fn query_string_and_percent_decoding_work() {
    let q = parse_query_string("view=service-flow&scope=Order%20Service&includeLibraries=true");
    assert_eq!(q.get("view").map(String::as_str), Some("service-flow"));
    assert_eq!(q.get("scope").map(String::as_str), Some("Order Service"));
    assert_eq!(q.get("includeLibraries").map(String::as_str), Some("true"));
    assert_eq!(percent_decode("a+b%2Fc"), "a b/c");
}

#[test]
fn root_metadata_route_returns_expected_contract() {
    let ctx = ServerContext {
        workspace_root: PathBuf::from("/workspace/sample-repo"),
        db_path: None,
        version: "2.0.0".to_owned(),
        parsers: std::sync::Arc::new(ce_parser_sdk::ParserRegistry::new()),
    };
    let req = crate::http::HttpRequest {
        method: "GET".to_owned(),
        path: "/".to_owned(),
        query: HashMap::new(),
        query_multi: HashMap::new(),
        headers: HashMap::new(),
        body: Vec::new(),
    };
    let resp = dispatch_http(&req, &ctx);
    assert_eq!(resp.status, 200);
    let val: serde_json::Value =
        serde_json::from_slice(&resp.body).expect("valid JSON response body");
    assert_eq!(val["service"], "CodeExplorer API Server");
    assert_eq!(val["wsEndpoint"], "/ws");
    assert_eq!(val["version"], "2.0.0");
}

#[test]
fn project_map_outbound_libraries_exclude_test_only_calls() {
    use ce_ontology::{NodeKind, RelationshipKind};
    use ce_storage::{IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord};
    use std::time::{SystemTime, UNIX_EPOCH};

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("ce_pm_test_filter_{nanos}"));
    let db_path = ce_storage::resolve_ce_data_dir(&dir).join(ce_storage::GRAPH_DB_FILE);

    let nodes = vec![
        IndexedNodeRecord {
            nid: 1,
            id: "proj:ce-cli",
            kind: NodeKind::Project,
            name: "ce-cli",
            path: Some("cli/crates/apps/ce-cli/Cargo.toml"),
            file_path: Some("cli/crates/apps/ce-cli/Cargo.toml"),
            properties_json: r#"{"role":"CliTool"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 2,
            id: "proj:ce-parser-rust",
            kind: NodeKind::Project,
            name: "ce-parser-rust",
            path: Some("cli/crates/parsers/rust/Cargo.toml"),
            file_path: Some("cli/crates/parsers/rust/Cargo.toml"),
            properties_json: r#"{"role":"Library"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 3,
            id: "proj:ce-analysis",
            kind: NodeKind::Project,
            name: "ce-analysis",
            path: Some("cli/crates/analysis/ce-analysis/Cargo.toml"),
            file_path: Some("cli/crates/analysis/ce-analysis/Cargo.toml"),
            properties_json: r#"{"role":"Library"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 4,
            id: "file:main.rs",
            kind: NodeKind::File,
            name: "main.rs",
            path: Some("cli/crates/apps/ce-cli/src/main.rs"),
            file_path: Some("cli/crates/apps/ce-cli/src/main.rs"),
            properties_json: r#"{"line_count":50}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 5,
            id: "file:cs_t2_rust.rs",
            kind: NodeKind::File,
            name: "cs_t2_rust.rs",
            path: Some("cli/crates/apps/ce-cli/tests/cs_t2_rust.rs"),
            file_path: Some("cli/crates/apps/ce-cli/tests/cs_t2_rust.rs"),
            properties_json: r#"{"line_count":40,"is_test":true}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 6,
            id: "fn:cmd_map",
            kind: NodeKind::Function,
            name: "cmd_map",
            path: None,
            file_path: Some("cli/crates/apps/ce-cli/src/main.rs"),
            properties_json: r#"{"start_line":10,"project_name":"ce-cli"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 7,
            id: "fn:test_rust_parser",
            kind: NodeKind::Function,
            name: "test_rust_parser",
            path: None,
            file_path: Some("cli/crates/apps/ce-cli/tests/cs_t2_rust.rs"),
            properties_json: r#"{"start_line":15,"is_test":true,"project_name":"ce-cli"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 8,
            id: "fn:parse_manifest",
            kind: NodeKind::Function,
            name: "parse_manifest_to_uast",
            path: None,
            file_path: Some("cli/crates/parsers/rust/src/cargo.rs"),
            properties_json: r#"{"start_line":5,"project_name":"ce-parser-rust"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 9,
            id: "fn:format_report",
            kind: NodeKind::Function,
            name: "format_report",
            path: None,
            file_path: Some("cli/crates/analysis/ce-analysis/src/models.rs"),
            properties_json: r#"{"start_line":20,"project_name":"ce-analysis"}"#.to_owned(),
        },
    ];
    let edges = vec![
        IndexedEdgeRecord {
            from_nid: 1,
            to_nid: 4,
            kind: RelationshipKind::Contains,
            properties_json: None,
        },
        IndexedEdgeRecord {
            from_nid: 1,
            to_nid: 5,
            kind: RelationshipKind::Contains,
            properties_json: None,
        },
        IndexedEdgeRecord {
            from_nid: 6,
            to_nid: 9,
            kind: RelationshipKind::Calls,
            properties_json: None,
        },
        IndexedEdgeRecord {
            from_nid: 7,
            to_nid: 8,
            kind: RelationshipKind::Calls,
            properties_json: None,
        },
    ];
    IndexedGraphWriter::write_atomic(&db_path, &dir, &nodes, &edges, &[], &[], false)
        .expect("write test graph");

    let ctx = ServerContext {
        workspace_root: dir.clone(),
        db_path: Some(db_path),
        version: "2.0.0".to_owned(),
        parsers: std::sync::Arc::new(ce_parser_sdk::ParserRegistry::new()),
    };

    let dto = crate::views_project::build_project_map_dto(&ctx, Some("ce-cli"))
        .expect("build_project_map_dto");
    let node_names: Vec<&str> = dto["nodes"]
        .as_array()
        .expect("nodes array")
        .iter()
        .filter_map(|n| n["name"].as_str())
        .collect();
    assert!(
        node_names.contains(&"ce-analysis"),
        "production outbound call target must remain in ProjectMap libraries, got: {node_names:?}"
    );
    assert!(
        !node_names.contains(&"ce-parser-rust"),
        "test-only outbound CALLS must not attach library nodes in ProjectMap, got: {node_names:?}"
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn project_dependencies_places_cli_tool_on_orbit_zero_and_aggregates_production_calls() {
    use ce_ontology::{NodeKind, RelationshipKind};
    use ce_storage::{IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord};
    use std::time::{SystemTime, UNIX_EPOCH};

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("ce_pdeps_calls_{nanos}"));
    let db_path = ce_storage::resolve_ce_data_dir(&dir).join(ce_storage::GRAPH_DB_FILE);

    let nodes = vec![
        IndexedNodeRecord {
            nid: 1,
            id: "proj:vscode",
            kind: NodeKind::Project,
            name: "code-explorer-vscode",
            path: Some("vscode-extension/package.json"),
            file_path: Some("vscode-extension/package.json"),
            properties_json: r#"{"role":"App"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 2,
            id: "proj:ce-cli",
            kind: NodeKind::Project,
            name: "ce-cli",
            path: Some("cli/crates/apps/ce-cli/Cargo.toml"),
            file_path: Some("cli/crates/apps/ce-cli/Cargo.toml"),
            properties_json: r#"{"role":"CliTool"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 3,
            id: "proj:ce-server",
            kind: NodeKind::Project,
            name: "ce-server",
            path: Some("cli/crates/apps/ce-server/Cargo.toml"),
            file_path: Some("cli/crates/apps/ce-server/Cargo.toml"),
            properties_json: r#"{"role":"Library"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 4,
            id: "proj:ce-parser-rust",
            kind: NodeKind::Project,
            name: "ce-parser-rust",
            path: Some("cli/crates/parsers/rust/Cargo.toml"),
            file_path: Some("cli/crates/parsers/rust/Cargo.toml"),
            properties_json: r#"{"role":"Library"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 5,
            id: "fn:cli_run",
            kind: NodeKind::Function,
            name: "run",
            path: None,
            file_path: Some("cli/crates/apps/ce-cli/src/main.rs"),
            properties_json: r#"{"project_name":"ce-cli"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 6,
            id: "fn:srv_dispatch",
            kind: NodeKind::Function,
            name: "dispatch",
            path: None,
            file_path: Some("cli/crates/apps/ce-server/src/server.rs"),
            properties_json: r#"{"project_name":"ce-server"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 7,
            id: "fn:cli_test",
            kind: NodeKind::Function,
            name: "test_rust_parser",
            path: None,
            file_path: Some("cli/crates/apps/ce-cli/tests/cs_t2_rust.rs"),
            properties_json: r#"{"project_name":"ce-cli","is_test":true}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 8,
            id: "fn:rust_parse",
            kind: NodeKind::Function,
            name: "parse_manifest_to_uast",
            path: None,
            file_path: Some("cli/crates/parsers/rust/src/cargo.rs"),
            properties_json: r#"{"project_name":"ce-parser-rust"}"#.to_owned(),
        },
    ];
    let edges = vec![
        IndexedEdgeRecord {
            from_nid: 2,
            to_nid: 3,
            kind: RelationshipKind::DependsOn,
            properties_json: None,
        },
        IndexedEdgeRecord {
            from_nid: 2,
            to_nid: 4,
            kind: RelationshipKind::DependsOn,
            properties_json: None,
        },
        IndexedEdgeRecord {
            from_nid: 5,
            to_nid: 6,
            kind: RelationshipKind::Calls,
            properties_json: None,
        },
        IndexedEdgeRecord {
            from_nid: 7,
            to_nid: 8,
            kind: RelationshipKind::Calls,
            properties_json: None,
        },
    ];
    IndexedGraphWriter::write_atomic(&db_path, &dir, &nodes, &edges, &[], &[], false)
        .expect("write test graph");

    let ctx = ServerContext {
        workspace_root: dir.clone(),
        db_path: Some(db_path),
        version: "2.0.0".to_owned(),
        parsers: std::sync::Arc::new(ce_parser_sdk::ParserRegistry::new()),
    };

    let dto = crate::views_project::build_project_dependencies_dto(&ctx, None, false)
        .expect("build_project_dependencies_dto");
    let nodes_arr = dto["nodes"].as_array().expect("nodes array");
    let ce_cli = nodes_arr
        .iter()
        .find(|n| n["name"] == "ce-cli")
        .expect("ce-cli node");
    assert_eq!(
        ce_cli["properties"]["tier"], "0",
        "CliTool root must land on Orbit 0 even when an App project exists: {ce_cli}"
    );
    let ce_server = nodes_arr
        .iter()
        .find(|n| n["name"] == "ce-server")
        .expect("ce-server node");
    assert_eq!(
        ce_server["properties"]["tier"], "1",
        "Direct dependency of Orbit 0 CliTool must land on Orbit 1: {ce_server}"
    );

    let call_edges: Vec<serde_json::Value> = serde_json::from_str(
        dto["metadata"]["call_edges_json"]
            .as_str()
            .expect("call_edges_json"),
    )
    .expect("valid call_edges_json");
    assert!(
        call_edges
            .iter()
            .any(|e| e["source"] == "proj:ce-cli" && e["target"] == "proj:ce-server" && e["callCount"] == 1),
        "production CALLS must be aggregated into call_edges_json: {call_edges:?}"
    );
    assert!(
        !call_edges
            .iter()
            .any(|e| e["source"] == "proj:ce-cli" && e["target"] == "proj:ce-parser-rust"),
        "test-only CALLS must NOT enter production call_edges_json: {call_edges:?}"
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn topological_orbit_layers_handles_shortcuts_cycles_and_10_orbit_cap() {
    use crate::views_project::{MAX_DYNAMIC_ORBITS, compute_topological_orbit_layers};

    // Shortcut edge cli -> ontology must NOT pull ontology inward to Orbit 1
    let nodes: Vec<String> = ["cli", "indexing", "parsers", "uast", "ontology"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let edges: Vec<(String, String)> = vec![
        ("cli".into(), "indexing".into()),
        ("indexing".into(), "parsers".into()),
        ("parsers".into(), "uast".into()),
        ("uast".into(), "ontology".into()),
        ("cli".into(), "ontology".into()),
    ];
    let (orbits, depths, max_orbit) =
        compute_topological_orbit_layers(&nodes, &edges, MAX_DYNAMIC_ORBITS);
    assert_eq!(orbits["cli"], 0);
    assert_eq!(orbits["indexing"], 1);
    assert_eq!(orbits["parsers"], 2);
    assert_eq!(orbits["uast"], 3);
    assert_eq!(orbits["ontology"], 4);
    assert_eq!(depths["ontology"], 4);
    assert_eq!(max_orbit, 4);

    // Cycles collapse into a single SCC orbit, downstream moves outward
    let cyc_nodes: Vec<String> = ["root", "a", "b", "leaf"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let cyc_edges = vec![
        ("root".into(), "a".into()),
        ("a".into(), "b".into()),
        ("b".into(), "a".into()),
        ("b".into(), "leaf".into()),
    ];
    let (cyc_orbits, _, _) =
        compute_topological_orbit_layers(&cyc_nodes, &cyc_edges, MAX_DYNAMIC_ORBITS);
    assert_eq!(cyc_orbits["root"], 0);
    assert_eq!(cyc_orbits["a"], 1);
    assert_eq!(cyc_orbits["b"], 1);
    assert_eq!(cyc_orbits["leaf"], 2);

    // 15-layer chain compresses monotonically into max 10 orbits (0..=9)
    let deep_nodes: Vec<String> = (0..15).map(|i| format!("n{i}")).collect();
    let deep_edges: Vec<(String, String)> = (0..14)
        .map(|i| (format!("n{i}"), format!("n{}", i + 1)))
        .collect();
    let (deep_orbits, _, deep_max) =
        compute_topological_orbit_layers(&deep_nodes, &deep_edges, MAX_DYNAMIC_ORBITS);
    assert_eq!(deep_orbits["n0"], 0);
    assert_eq!(deep_orbits["n14"], 9);
    assert_eq!(deep_max, 9);
    for i in 0..14 {
        assert!(deep_orbits[&format!("n{i}")] <= deep_orbits[&format!("n{}", i + 1)]);
    }
}

#[test]
fn graph_size_limits_short_circuits_634_project_workspace_and_allows_scope_or_force() {
    use crate::views::{
        DEFAULT_MAX_RENDER_EDGES, DEFAULT_MAX_RENDER_NODES, GraphSizeLimits, ViewQueryOptions,
        build_view_graph_with_opts,
    };
    use ce_ontology::{NodeKind, RelationshipKind};
    use ce_storage::{IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord};
    use std::time::{Instant, SystemTime, UNIX_EPOCH};

    assert_eq!(
        GraphSizeLimits::resolve(None, None, false),
        Some(GraphSizeLimits {
            max_nodes: DEFAULT_MAX_RENDER_NODES,
            max_edges: DEFAULT_MAX_RENDER_EDGES
        })
    );
    assert_eq!(GraphSizeLimits::resolve(None, None, true), None);
    assert_eq!(GraphSizeLimits::resolve(Some(0), Some(0), false), None);

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("ce_large_graph_634_{nanos}"));
    let db_path = ce_storage::resolve_ce_data_dir(&dir).join(ce_storage::GRAPH_DB_FILE);

    let total_projects = 634usize;
    let ids: Vec<String> = (0..total_projects).map(|i| format!("ws:p:proj-{i:03}")).collect();
    let names: Vec<String> = (0..total_projects).map(|i| format!("proj-{i:03}")).collect();
    let paths: Vec<String> = (0..total_projects)
        .map(|i| format!("services/proj-{i:03}/Cargo.toml"))
        .collect();

    let mut nodes: Vec<IndexedNodeRecord<'_>> = Vec::with_capacity(total_projects);
    for i in 0..total_projects {
        nodes.push(IndexedNodeRecord {
            nid: (i + 1) as i64,
            id: &ids[i],
            kind: NodeKind::Project,
            name: &names[i],
            path: Some(&paths[i]),
            file_path: Some(&paths[i]),
            properties_json: r#"{"role":"Service"}"#.to_owned(),
        });
    }

    // Chain + fan-out dependencies across 634 projects
    let mut edges: Vec<IndexedEdgeRecord> = Vec::with_capacity(total_projects * 2);
    for i in 0..(total_projects - 1) {
        edges.push(IndexedEdgeRecord {
            from_nid: (i + 1) as i64,
            to_nid: (i + 2) as i64,
            kind: RelationshipKind::DependsOn,
            properties_json: None,
        });
        if i + 5 < total_projects {
            edges.push(IndexedEdgeRecord {
                from_nid: (i + 1) as i64,
                to_nid: (i + 6) as i64,
                kind: RelationshipKind::DependsOn,
                properties_json: None,
            });
        }
    }

    IndexedGraphWriter::write_atomic(&db_path, &dir, &nodes, &edges, &[], &[], false)
        .expect("write 634-project graph");

    let ctx = ServerContext {
        workspace_root: dir.clone(),
        db_path: Some(db_path),
        version: "2.3.2".to_owned(),
        parsers: std::sync::Arc::new(ce_parser_sdk::ParserRegistry::new()),
    };

    // 1. Default unscoped project-dependencies must short-circuit cleanly with metadata + 634 availableProjects
    let t0 = Instant::now();
    let guarded = build_view_graph_with_opts(
        &ctx,
        &ViewQueryOptions {
            view: "project-dependencies",
            ..Default::default()
        },
    )
    .expect("guarded project-dependencies");
    assert!(
        t0.elapsed().as_millis() < 2000,
        "pre-flight guard on 634 projects should be fast, took {:?}",
        t0.elapsed()
    );
    assert_eq!(guarded["metadata"]["graphTooLarge"], "true");
    assert_eq!(guarded["metadata"]["totalNodes"], "634");
    assert_eq!(guarded["nodes"].as_array().map_or(99, Vec::len), 0);
    assert_eq!(guarded["edges"].as_array().map_or(99, Vec::len), 0);
    let avail: Vec<serde_json::Value> = serde_json::from_str(
        guarded["metadata"]["availableProjects"]
            .as_str()
            .expect("availableProjects json"),
    )
    .expect("parse availableProjects");
    assert_eq!(avail.len(), 634);

    // 2. Scoped 1-hop query on a single project must succeed without triggering guard
    let scoped = build_view_graph_with_opts(
        &ctx,
        &ViewQueryOptions {
            view: "project-dependencies",
            scope: Some("proj-010"),
            ..Default::default()
        },
    )
    .expect("scoped project-dependencies");
    assert!(scoped["metadata"].get("graphTooLarge").is_none());
    let scoped_nodes = scoped["nodes"].as_array().expect("scoped nodes");
    assert!(
        !scoped_nodes.is_empty() && scoped_nodes.len() <= 10,
        "1-hop neighborhood around proj-010 should stay small, got {}",
        scoped_nodes.len()
    );

    // 3. Explicit force=true bypasses guard and returns all 634 projects
    let forced = build_view_graph_with_opts(
        &ctx,
        &ViewQueryOptions {
            view: "project-dependencies",
            force: true,
            ..Default::default()
        },
    )
    .expect("forced project-dependencies");
    assert!(forced["metadata"].get("graphTooLarge").is_none());
    assert_eq!(forced["nodes"].as_array().map_or(0, Vec::len), 634);

    // 4. SystemContext (C1) is guarded on 634 projects, while Tiers (collapsible DOM cards) is exempt by default
    let c1_guarded = build_view_graph_with_opts(
        &ctx,
        &ViewQueryOptions {
            view: "systemcontext",
            include_libs: true,
            ..Default::default()
        },
    )
    .expect("guarded systemcontext");
    assert_eq!(c1_guarded["metadata"]["graphTooLarge"], "true");
    assert_eq!(c1_guarded["nodes"].as_array().map_or(99, Vec::len), 0);

    let tiers = build_view_graph_with_opts(
        &ctx,
        &ViewQueryOptions {
            view: "layers",
            include_libs: true,
            ..Default::default()
        },
    )
    .expect("layers tiers view");
    assert!(tiers["metadata"].get("graphTooLarge").is_none());
    assert_eq!(tiers["nodes"].as_array().map_or(0, Vec::len), 634);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn l5_cluster_nodes_power_distinct_clustered_and_flat_query_paths_on_634_projects() {
    use crate::views::{ViewQueryOptions, build_view_graph_with_opts};
    use ce_ontology::{NodeKind, RelationshipKind};
    use ce_storage::{GraphStore, IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord};
    use std::collections::BTreeMap;
    use std::time::{Instant, SystemTime, UNIX_EPOCH};

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("ce_l5_clusters_634_{nanos}"));
    let db_path = ce_storage::resolve_ce_data_dir(&dir).join(ce_storage::GRAPH_DB_FILE);

    // Build 634 projects grouped into 10 cohesive domain families with dense intra-family deps
    let total_projects = 634usize;
    let domains = [
        "billing", "orders", "shipping", "inventory", "identity", "catalog", "payments",
        "analytics", "notify", "search",
    ];
    let ids: Vec<String> = (0..total_projects)
        .map(|i| {
            let d = domains[i % domains.len()];
            format!("ws:p:{d}-svc-{i:03}")
        })
        .collect();
    let names: Vec<String> = (0..total_projects)
        .map(|i| {
            let d = domains[i % domains.len()];
            format!("{d}-svc-{i:03}")
        })
        .collect();
    let paths: Vec<String> = (0..total_projects)
        .map(|i| {
            let d = domains[i % domains.len()];
            format!("{d}/{d}-svc-{i:03}/Cargo.toml")
        })
        .collect();

    let mut nodes: Vec<IndexedNodeRecord<'_>> = Vec::with_capacity(total_projects + 2);
    nodes.push(IndexedNodeRecord {
        nid: 1,
        id: "ws:root",
        kind: NodeKind::Workspace,
        name: "workspace",
        path: None,
        file_path: None,
        properties_json: r#"{"root_path":"."}"#.to_owned(),
    });
    for i in 0..total_projects {
        nodes.push(IndexedNodeRecord {
            nid: (i + 2) as i64,
            id: &ids[i],
            kind: NodeKind::Project,
            name: &names[i],
            path: Some(&paths[i]),
            file_path: Some(&paths[i]),
            properties_json: r#"{"role":"Service","language":"rust"}"#.to_owned(),
        });
    }
    let db_nid = (total_projects + 2) as i64;
    nodes.push(IndexedNodeRecord {
        nid: db_nid,
        id: "ws:res:db:shared_pg",
        kind: NodeKind::Database,
        name: "shared_pg",
        path: None,
        file_path: None,
        properties_json: r#"{"engine":"PostgreSql"}"#.to_owned(),
    });

    // Intra-domain edges so Leiden forms clean multi-project clusters + shared DB usage
    let mut edges: Vec<IndexedEdgeRecord> = Vec::with_capacity(total_projects * 2);
    for i in 0..total_projects {
        if i + domains.len() < total_projects {
            edges.push(IndexedEdgeRecord {
                from_nid: (i + 2) as i64,
                to_nid: (i + domains.len() + 2) as i64,
                kind: RelationshipKind::DependsOn,
                properties_json: None,
            });
        }
        if i % 25 == 0 && i + 1 < total_projects {
            edges.push(IndexedEdgeRecord {
                from_nid: (i + 2) as i64,
                to_nid: (i + 3) as i64,
                kind: RelationshipKind::DependsOn,
                properties_json: None,
            });
        }
        if i < 2 {
            edges.push(IndexedEdgeRecord {
                from_nid: (i + 2) as i64,
                to_nid: db_nid,
                kind: RelationshipKind::UsesDb,
                properties_json: None,
            });
        }
    }

    IndexedGraphWriter::write_atomic(&db_path, &dir, &nodes, &edges, &[], &[], false)
        .expect("write 634-project graph");

    // Materialize native Layer 5 `:Cluster` nodes and top-down edges (identical to Stage 5.10)
    let parsers = ce_parser_sdk::ParserRegistry::new();
    ce_indexing::passes::clusters::refresh_l5_clusters_in_db(&db_path, &dir, &parsers)
        .expect("materialize L5 clusters");

    // Verify native L5 `:Cluster` nodes exist in SQLite and ZERO upward edges point to `:Cluster`!
    {
        let ro = GraphStore::open_read_only(&db_path).expect("open read-only");
        let empty = BTreeMap::new();
        let cluster_cnt = ro
            .execute_cypher("MATCH (c:Cluster) RETURN count(c) AS cnt", &empty)
            .expect("cypher cluster count")
            .rows[0][0]
            .as_i64()
            .unwrap_or(0);
        assert!(cluster_cnt >= 1, "expected native L5 :Cluster nodes, got {cluster_cnt}");

        let upward_to_cluster = ro
            .execute_sql(
                &format!(
                    "SELECT COUNT(*) FROM edges e \
                     JOIN nodes s ON s.nid = e.from_id \
                     JOIN nodes t ON t.nid = e.to_id \
                     WHERE t.kind = {} AND s.kind NOT IN ({}, {})",
                    NodeKind::Cluster.id(),
                    NodeKind::Cluster.id(),
                    NodeKind::LogicalStructure.id()
                ),
                &empty,
            )
            .expect("check zero upward edges to Cluster")
            .rows[0][0]
            .as_i64()
            .unwrap_or(-1);
        assert_eq!(
            upward_to_cluster, 0,
            "lower-layer nodes must NEVER have outgoing edges pointing up to L5 :Cluster"
        );
    }

    let ctx = ServerContext {
        workspace_root: dir.clone(),
        db_path: Some(db_path.clone()),
        version: "2.3.2".to_owned(),
        parsers: std::sync::Arc::new(parsers),
    };

    // PATH A1: Clusters ON (collapsed overview) reads native L5 `:Cluster` nodes directly from SQLite!
    let t_clustered = Instant::now();
    let clustered_dto = build_view_graph_with_opts(
        &ctx,
        &ViewQueryOptions {
            view: "clusters",
            include_libs: true,
            ..Default::default()
        },
    )
    .expect("clustered query");
    assert!(
        t_clustered.elapsed().as_millis() < 500,
        "L5 clustered SQL query took too long: {:?}",
        t_clustered.elapsed()
    );
    assert_eq!(clustered_dto["metadata"]["isClustered"], "true");
    assert_eq!(clustered_dto["metadata"]["clusterSource"], "l5-graph");
    let c_nodes = clustered_dto["nodes"].as_array().expect("clustered nodes");
    assert!(
        !c_nodes.is_empty() && c_nodes.len() <= 150,
        "collapsed L5 clustered view on 634 projects should be compact, got {} nodes",
        c_nodes.len()
    );

    // PATH A2: Expanding a single cluster reads its `CONTAINS` children directly from SQLite!
    let first_cluster_id = c_nodes
        .iter()
        .find_map(|n| n["properties"]["cluster_id"].as_str().map(str::to_owned))
        .expect("at least one cluster node");
    let expanded_dto = build_view_graph_with_opts(
        &ctx,
        &ViewQueryOptions {
            view: "clusters",
            include_libs: true,
            expanded_clusters: vec![first_cluster_id],
            force: true,
            ..Default::default()
        },
    )
    .expect("expanded cluster query");
    assert_eq!(expanded_dto["metadata"]["isClustered"], "true");
    assert_eq!(expanded_dto["metadata"]["clusterSource"], "l5-graph");

    // PATH B1: Clusters OFF (`clustered=false`) on 634 projects short-circuits via flat-preflight-guard!
    let t_flat_guard = Instant::now();
    let flat_guarded = build_view_graph_with_opts(
        &ctx,
        &ViewQueryOptions {
            view: "domain",
            include_libs: true,
            clustered: Some(false),
            ..Default::default()
        },
    )
    .expect("flat guarded query");
    assert!(
        t_flat_guard.elapsed().as_millis() < 250,
        "flat preflight guard should be near-instant, took {:?}",
        t_flat_guard.elapsed()
    );
    assert_eq!(flat_guarded["metadata"]["graphTooLarge"], "true");
    assert_eq!(flat_guarded["metadata"]["isClustered"], "false");
    assert_eq!(flat_guarded["metadata"]["autoClusterEligible"], "true");
    assert_eq!(flat_guarded["metadata"]["clusterSource"], "flat-preflight-guard");
    assert_eq!(flat_guarded["nodes"].as_array().map_or(99, Vec::len), 0);

    // PATH B2: Clusters OFF with `force=true` runs direct flat query and returns 634 projects (+ shared DB), zero `:Cluster` nodes!
    let flat_forced = build_view_graph_with_opts(
        &ctx,
        &ViewQueryOptions {
            view: "domain",
            include_libs: true,
            clustered: Some(false),
            force: true,
            ..Default::default()
        },
    )
    .expect("flat forced query");
    assert!(flat_forced["metadata"].get("graphTooLarge").is_none());
    assert_eq!(flat_forced["metadata"]["isClustered"], "false");
    assert_eq!(flat_forced["metadata"]["clusterSource"], "flat-direct");
    let flat_nodes = flat_forced["nodes"].as_array().expect("flat nodes");
    assert!(
        flat_nodes.len() >= total_projects,
        "expected >= {total_projects} flat nodes, got {}",
        flat_nodes.len()
    );
    assert!(
        flat_nodes.iter().all(|n| n["kind"] != "Cluster"),
        "flat unclustered view must never include L5 :Cluster nodes"
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn server_type_grouping_and_hiding_run_before_size_guard() {
    use crate::views::{
        GraphSizeLimits, apply_graph_size_guard, apply_type_visibility_and_grouping,
    };
    use serde_json::json;

    // 10 Library nodes + 2 Service nodes = 12 nodes total; limit = 5 nodes.
    let mut nodes = vec![
        json!({ "id": "svc-1", "name": "Orders", "displayName": "Orders", "kind": "Service", "properties": { "tier": "1" } }),
        json!({ "id": "svc-2", "name": "Billing", "displayName": "Billing", "kind": "Service", "properties": { "tier": "2" } }),
    ];
    let mut edges = Vec::new();
    for i in 0..10 {
        let lid = format!("lib-{i}");
        nodes.push(json!({
            "id": lid,
            "name": format!("Lib{i}"),
            "displayName": format!("Lib{i}"),
            "kind": "Library",
            "properties": { "tier": "5" }
        }));
        edges.push(json!({
            "source": "svc-1",
            "target": format!("lib-{i}"),
            "kind": "DEPENDS_ON",
            "weight": 1
        }));
    }
    let raw = json!({ "nodes": nodes, "edges": edges, "metadata": {} });
    let limits = Some(GraphSizeLimits {
        max_nodes: 5,
        max_edges: 50,
    });

    // Without grouping: blocked by size guard (12 > 5).
    let ungrouped_guarded = apply_graph_size_guard(raw.clone(), limits);
    assert_eq!(ungrouped_guarded["metadata"]["graphTooLarge"], "true");

    // With Library grouped: 10 Libraries collapse into 1 `group:kind:Library` -> 3 nodes total -> passes guard!
    let grouped = apply_type_visibility_and_grouping(raw.clone(), &[], &["Library".into()]);
    let grouped_checked = apply_graph_size_guard(grouped, limits);
    assert!(grouped_checked["metadata"].get("graphTooLarge").is_none());
    let g_nodes = grouped_checked["nodes"].as_array().expect("grouped nodes");
    assert_eq!(g_nodes.len(), 3);
    let lib_group = g_nodes
        .iter()
        .find(|n| n["id"] == "group:kind:Library")
        .expect("synthesized Library group node");
    assert_eq!(lib_group["properties"]["is_group"], "true");
    assert_eq!(lib_group["properties"]["member_count"], "10");

    // All 10 edges from svc-1 -> lib-* merge into 1 edge with weight=10.
    let g_edges = grouped_checked["edges"].as_array().expect("grouped edges");
    assert_eq!(g_edges.len(), 1);
    assert_eq!(g_edges[0]["source"], "svc-1");
    assert_eq!(g_edges[0]["target"], "group:kind:Library");
    assert_eq!(g_edges[0]["weight"], 10);

    // With Library hidden: 2 Service nodes remain -> passes guard with 0 edges.
    let hidden = apply_type_visibility_and_grouping(raw, &["Library".into()], &[]);
    let hidden_checked = apply_graph_size_guard(hidden, limits);
    assert!(hidden_checked["metadata"].get("graphTooLarge").is_none());
    assert_eq!(hidden_checked["nodes"].as_array().unwrap().len(), 2);
    assert_eq!(hidden_checked["edges"].as_array().unwrap().len(), 0);
}

#[test]
fn l5_role_mode_collapses_unclustered_standalone_libraries_into_shared_libraries_cluster() {
    use crate::views::{ViewQueryOptions, build_view_graph_with_opts};
    use ce_ontology::{NodeKind, RelationshipKind};
    use ce_storage::{IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord};

    let dir = std::env::temp_dir().join(format!(
        "ce_l5_libs_collapse_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let db_path = ce_storage::resolve_ce_data_dir(&dir).join(ce_storage::GRAPH_DB_FILE);

    let nodes = vec![
        IndexedNodeRecord {
            nid: 1,
            id: "cluster:services",
            kind: NodeKind::Cluster,
            name: "services",
            path: None,
            file_path: None,
            properties_json: r#"{"cluster_id":"services","display_name":"Services","cluster_kind":"ServiceCluster","is_sub_cluster":false,"unit_count":2,"project_count":2,"is_library":false}"#.into(),
        },
        IndexedNodeRecord {
            nid: 2,
            id: "proj:svc-a",
            kind: NodeKind::Project,
            name: "SvcA",
            path: Some("src/SvcA"),
            file_path: Some("src/SvcA/SvcA.csproj"),
            properties_json: r#"{"language":"csharp","role":"Service"}"#.into(),
        },
        IndexedNodeRecord {
            nid: 3,
            id: "proj:lib-1",
            kind: NodeKind::Project,
            name: "CommonLib1",
            path: Some("src/CommonLib1"),
            file_path: Some("src/CommonLib1/CommonLib1.csproj"),
            properties_json: r#"{"language":"csharp","role":"Library"}"#.into(),
        },
        IndexedNodeRecord {
            nid: 4,
            id: "proj:lib-2",
            kind: NodeKind::Project,
            name: "CommonLib2",
            path: Some("src/CommonLib2"),
            file_path: Some("src/CommonLib2/CommonLib2.csproj"),
            properties_json: r#"{"language":"csharp","role":"Library"}"#.into(),
        },
        IndexedNodeRecord {
            nid: 5,
            id: "proj:lib-3",
            kind: NodeKind::Project,
            name: "CommonLib3",
            path: Some("src/CommonLib3"),
            file_path: Some("src/CommonLib3/CommonLib3.csproj"),
            properties_json: r#"{"language":"csharp","role":"Library"}"#.into(),
        },
    ];
    let edges = vec![
        IndexedEdgeRecord {
            from_nid: 1,
            to_nid: 2,
            kind: RelationshipKind::Contains,
            properties_json: None,
        },
        IndexedEdgeRecord {
            from_nid: 1,
            to_nid: 3,
            kind: RelationshipKind::DependsOn,
            properties_json: None,
        },
        IndexedEdgeRecord {
            from_nid: 1,
            to_nid: 4,
            kind: RelationshipKind::DependsOn,
            properties_json: None,
        },
    ];
    IndexedGraphWriter::write_atomic(&db_path, &dir, &nodes, &edges, &[], &[], false)
        .expect("write test graph");

    let ctx = ServerContext {
        workspace_root: dir.clone(),
        db_path: Some(db_path),
        version: "2.5.3".into(),
        parsers: std::sync::Arc::new(ce_parser_sdk::ParserRegistry::new()),
    };

    // Collapsed By Role: all 3 unclustered Library projects fold into 1 `cluster:shared-libraries` node.
    let collapsed = build_view_graph_with_opts(
        &ctx,
        &ViewQueryOptions {
            view: "clusters",
            include_libs: true,
            cluster_mode: Some(crate::cluster_projector::ClusterMode::Role),
            ..Default::default()
        },
    )
    .expect("role clustered query");
    let c_nodes = collapsed["nodes"].as_array().unwrap();
    assert!(
        !c_nodes.iter().any(|n| n["id"] == "proj:lib-1" || n["id"] == "proj:lib-2" || n["id"] == "proj:lib-3"),
        "standalone libraries must be collapsed in By Role mode: {c_nodes:?}"
    );
    let lib_cluster = c_nodes
        .iter()
        .find(|n| n["id"] == "cluster:shared-libraries")
        .expect("synthetic shared-libraries cluster node");
    assert_eq!(lib_cluster["kind"], "Library");
    assert_eq!(lib_cluster["properties"]["is_cluster"], "true");
    assert_eq!(lib_cluster["properties"]["member_count"], "3");

    // Expanded: requesting `shared-libraries` reveals all 3 individual Library nodes.
    let expanded = build_view_graph_with_opts(
        &ctx,
        &ViewQueryOptions {
            view: "clusters",
            include_libs: true,
            cluster_mode: Some(crate::cluster_projector::ClusterMode::Role),
            expanded_clusters: vec!["shared-libraries".into()],
            ..Default::default()
        },
    )
    .expect("role expanded query");
    let e_nodes = expanded["nodes"].as_array().unwrap();
    assert!(e_nodes.iter().any(|n| n["id"] == "proj:lib-1"));
    assert!(e_nodes.iter().any(|n| n["id"] == "proj:lib-2"));
    assert!(e_nodes.iter().any(|n| n["id"] == "proj:lib-3"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn l5_by_role_excludes_in_process_mediatr_topics_and_preserves_role_cluster_kinds() {
    use crate::views::{ViewQueryOptions, build_view_graph_with_opts};
    use ce_ontology::{BrokerKind, ClusterProps, NodeKind, RelationshipKind, TopicProps};
    use ce_storage::{IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord};

    let dir = std::env::temp_dir().join(format!(
        "ce_l5_mediatr_role_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("graph.db");

    let svc_cluster_props = ClusterProps {
        cluster_id: "services".into(),
        cluster_kind: "ServiceCluster".into(),
        zone: Some("ingress".into()),
        unit_count: 14,
        project_count: 14,
        ..Default::default()
    };
    let cli_cluster_props = ClusterProps {
        cluster_id: "cli-tools".into(),
        cluster_kind: "ServiceCluster".into(),
        zone: Some("ingress".into()),
        unit_count: 5,
        project_count: 5,
        ..Default::default()
    };
    let mediatr_topic = TopicProps {
        broker: Some(BrokerKind::MediatR),
        ..Default::default()
    };
    let kafka_topic = TopicProps {
        broker: Some(BrokerKind::Kafka),
        ..Default::default()
    };

    let nodes = vec![
        IndexedNodeRecord {
            nid: 1,
            id: "cluster:services",
            kind: NodeKind::Cluster,
            name: "Services",
            path: None,
            file_path: None,
            properties_json: serde_json::to_string(&svc_cluster_props).unwrap(),
        },
        IndexedNodeRecord {
            nid: 2,
            id: "cluster:cli-tools",
            kind: NodeKind::Cluster,
            name: "CLI Tools",
            path: None,
            file_path: None,
            properties_json: serde_json::to_string(&cli_cluster_props).unwrap(),
        },
        IndexedNodeRecord {
            nid: 3,
            id: "topic:mediatr:mediatr-request",
            kind: NodeKind::Topic,
            name: "mediatr-request",
            path: None,
            file_path: None,
            properties_json: serde_json::to_string(&mediatr_topic).unwrap(),
        },
        IndexedNodeRecord {
            nid: 4,
            id: "topic:kafka:orders-events",
            kind: NodeKind::Topic,
            name: "orders-events",
            path: None,
            file_path: None,
            properties_json: serde_json::to_string(&kafka_topic).unwrap(),
        },
    ];
    let edges = vec![
        IndexedEdgeRecord {
            from_nid: 1,
            to_nid: 3,
            kind: RelationshipKind::PublishesTo,
            properties_json: None,
        },
        IndexedEdgeRecord {
            from_nid: 2,
            to_nid: 3,
            kind: RelationshipKind::SubscribesTo,
            properties_json: None,
        },
        IndexedEdgeRecord {
            from_nid: 1,
            to_nid: 4,
            kind: RelationshipKind::PublishesTo,
            properties_json: None,
        },
        IndexedEdgeRecord {
            from_nid: 2,
            to_nid: 4,
            kind: RelationshipKind::SubscribesTo,
            properties_json: None,
        },
    ];
    IndexedGraphWriter::write_atomic(&db_path, &dir, &nodes, &edges, &[], &[], false)
        .expect("write test graph");

    let ctx = ServerContext {
        workspace_root: dir.clone(),
        db_path: Some(db_path),
        version: "2.5.3".into(),
        parsers: std::sync::Arc::new(ce_parser_sdk::ParserRegistry::new()),
    };

    let dto = build_view_graph_with_opts(
        &ctx,
        &ViewQueryOptions {
            view: "clusters",
            include_libs: true,
            cluster_mode: Some(crate::cluster_projector::ClusterMode::Role),
            ..Default::default()
        },
    )
    .expect("l5 role graph");
    let out_nodes = dto["nodes"].as_array().unwrap();
    assert!(
        !out_nodes
            .iter()
            .any(|n| n["id"] == "topic:mediatr:mediatr-request"),
        "in-process MediatR topic must never leak onto L5 Architecture Map: {out_nodes:?}"
    );
    assert!(
        out_nodes
            .iter()
            .any(|n| n["id"] == "topic:kafka:orders-events"),
        "out-of-process Kafka topic must remain visible: {out_nodes:?}"
    );
    let svc_node = out_nodes
        .iter()
        .find(|n| n["id"] == "cluster:services")
        .expect("services cluster");
    assert_eq!(svc_node["kind"], "Service");
    assert_eq!(svc_node["properties"]["displayTag"], "SVC");

    let cli_node = out_nodes
        .iter()
        .find(|n| n["id"] == "cluster:cli-tools")
        .expect("cli-tools cluster");
    assert_eq!(cli_node["kind"], "CliTool");
    assert_eq!(cli_node["properties"]["displayTag"], "CLI");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn l5_by_role_groups_shared_databases_and_expands_on_request() {
    use crate::views::{ViewQueryOptions, build_view_graph_with_opts};
    use ce_ontology::{ClusterProps, NodeKind, RelationshipKind};
    use ce_storage::{IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord};

    let dir = std::env::temp_dir().join(format!(
        "ce_l5_shared_infra_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("graph.db");

    let svc_props = ClusterProps {
        cluster_id: "services".into(),
        cluster_kind: "ServiceCluster".into(),
        zone: Some("ingress".into()),
        unit_count: 10,
        project_count: 10,
        ..Default::default()
    };
    let lib_props = ClusterProps {
        cluster_id: "shared-libraries".into(),
        cluster_kind: "SharedLibraries".into(),
        zone: Some("service".into()),
        is_library: true,
        unit_count: 8,
        project_count: 8,
        ..Default::default()
    };

    let nodes = vec![
        IndexedNodeRecord {
            nid: 1,
            id: "cluster:services",
            kind: NodeKind::Cluster,
            name: "Services",
            path: None,
            file_path: None,
            properties_json: serde_json::to_string(&svc_props).unwrap(),
        },
        IndexedNodeRecord {
            nid: 2,
            id: "cluster:shared-libraries",
            kind: NodeKind::Cluster,
            name: "Shared Libraries",
            path: None,
            file_path: None,
            properties_json: serde_json::to_string(&lib_props).unwrap(),
        },
        IndexedNodeRecord {
            nid: 3,
            id: "db:mongodb",
            kind: NodeKind::Database,
            name: "mongodb",
            path: None,
            file_path: None,
            properties_json: "{}".into(),
        },
        IndexedNodeRecord {
            nid: 4,
            id: "db:snowflake",
            kind: NodeKind::Database,
            name: "snowflake",
            path: None,
            file_path: None,
            properties_json: "{}".into(),
        },
        IndexedNodeRecord {
            nid: 5,
            id: "db:redis",
            kind: NodeKind::Database,
            name: "redis",
            path: None,
            file_path: None,
            properties_json: "{}".into(),
        },
    ];
    let edges = vec![
        IndexedEdgeRecord { from_nid: 1, to_nid: 3, kind: RelationshipKind::UsesDb, properties_json: None },
        IndexedEdgeRecord { from_nid: 2, to_nid: 3, kind: RelationshipKind::UsesDb, properties_json: None },
        IndexedEdgeRecord { from_nid: 1, to_nid: 4, kind: RelationshipKind::UsesDb, properties_json: None },
        IndexedEdgeRecord { from_nid: 2, to_nid: 4, kind: RelationshipKind::UsesDb, properties_json: None },
        IndexedEdgeRecord { from_nid: 1, to_nid: 5, kind: RelationshipKind::UsesDb, properties_json: None },
        IndexedEdgeRecord { from_nid: 2, to_nid: 5, kind: RelationshipKind::UsesDb, properties_json: None },
    ];
    IndexedGraphWriter::write_atomic(&db_path, &dir, &nodes, &edges, &[], &[], false)
        .expect("write test graph");

    let ctx = ServerContext {
        workspace_root: dir.clone(),
        db_path: Some(db_path),
        version: "2.5.3".into(),
        parsers: std::sync::Arc::new(ce_parser_sdk::ParserRegistry::new()),
    };

    let collapsed = build_view_graph_with_opts(
        &ctx,
        &ViewQueryOptions {
            view: "clusters",
            include_libs: true,
            cluster_mode: Some(crate::cluster_projector::ClusterMode::Role),
            ..Default::default()
        },
    )
    .expect("collapsed l5 role graph");
    let c_nodes = collapsed["nodes"].as_array().unwrap();
    let shared_db = c_nodes
        .iter()
        .find(|n| n["id"] == "cluster:shared:databases")
        .expect("3 shared databases must collapse into cluster:shared:databases");
    assert_eq!(shared_db["properties"]["member_count"], "3");
    assert!(!c_nodes.iter().any(|n| n["id"] == "db:mongodb"));
    let c_edges = collapsed["edges"].as_array().unwrap();
    let svc_to_shared = c_edges
        .iter()
        .find(|e| e["source"] == "cluster:services" && e["target"] == "cluster:shared:databases")
        .expect("rolled-up edge from services to shared databases");
    assert_eq!(svc_to_shared["properties"]["count"], "3");

    let expanded = build_view_graph_with_opts(
        &ctx,
        &ViewQueryOptions {
            view: "clusters",
            include_libs: true,
            cluster_mode: Some(crate::cluster_projector::ClusterMode::Role),
            expanded_clusters: vec!["cluster:shared:databases".into()],
            ..Default::default()
        },
    )
    .expect("expanded l5 role graph");
    let e_nodes = expanded["nodes"].as_array().unwrap();
    assert!(!e_nodes.iter().any(|n| n["id"] == "cluster:shared:databases"));
    assert!(e_nodes.iter().any(|n| n["id"] == "db:mongodb" && n["properties"]["parent_cluster_id"] == "shared:databases"));
    assert!(e_nodes.iter().any(|n| n["id"] == "db:snowflake"));
    assert!(e_nodes.iter().any(|n| n["id"] == "db:redis"));

    let _ = std::fs::remove_dir_all(&dir);
}
