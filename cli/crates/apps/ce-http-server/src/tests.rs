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
