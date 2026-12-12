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
