#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::collections::BTreeMap;
use std::path::Path;

use ce_storage::{GraphStore, StorageError, CURRENT_SCHEMA_VERSION};
use serde_json::Value;

fn resolve_live_graph_db() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../.codeexplorer/graph.db")
}

#[test]
fn in_memory_v7_schema_and_cypher_roundtrip() {
    let store = GraphStore::open_in_memory().expect("open_in_memory");
    assert_eq!(store.schema_version(), CURRENT_SCHEMA_VERSION);
    assert!(!store.is_read_only());

    let tax = store.get_taxonomy().expect("empty taxonomy");
    assert_eq!(tax.total_nodes, 0);
    assert_eq!(tax.total_edges, 0);

    // Reject write Cypher queries.
    let err = store
        .execute_cypher("CREATE (n:Type {name: 'Evil'})", &BTreeMap::new())
        .unwrap_err();
    assert!(matches!(err, StorageError::ReadOnlyViolation(_)));
}

#[test]
fn live_graph_db_taxonomy_cypher_and_symbol_search() {
    let db_path = resolve_live_graph_db();
    if !db_path.exists() {
        eprintln!("Skipping live graph.db test (file not found at {})", db_path.display());
        return;
    }

    let store = GraphStore::open_read_only(&db_path).expect("open_read_only on live graph.db");
    assert_eq!(store.schema_version(), CURRENT_SCHEMA_VERSION);
    assert!(store.is_read_only());

    // 1. Taxonomy check.
    let tax = store.get_taxonomy().expect("get_taxonomy");
    assert!(tax.total_nodes > 1_000, "expected >1000 nodes, got {}", tax.total_nodes);
    assert!(tax.total_edges > 1_000, "expected >1000 edges, got {}", tax.total_edges);
    assert!(
        tax.node_kinds.iter().any(|k| k.kind == "Project" && k.count > 0),
        "expected Project nodes in taxonomy"
    );
    assert!(
        tax.node_kinds.iter().any(|k| k.kind == "Type" && k.count > 0),
        "expected Type nodes in taxonomy"
    );
    assert!(
        tax.relationship_kinds
            .iter()
            .any(|r| r.kind == "CONTAINS" && r.count > 0),
        "expected CONTAINS edges in taxonomy"
    );
    assert!(!tax.triples.is_empty(), "expected observed triples");

    // 2. Cypher query with node labels & promoted columns.
    let res = store
        .execute_cypher(
            "MATCH (p:Project) RETURN p.name AS name, p.path AS path ORDER BY p.name LIMIT 10",
            &BTreeMap::new(),
        )
        .expect("project Cypher query");
    assert!(!res.is_empty(), "expected Project rows from Cypher");
    assert_eq!(res.columns, vec!["name", "path"]);

    // 3. Cypher query with typed edge (`DEPENDS_ON`) & named parameter (`@proj`).
    let mut params = BTreeMap::new();
    params.insert("proj".to_string(), Value::String("ce-".to_string()));
    let edge_res = store
        .execute_cypher(
            "MATCH (a:Project)-[:DEPENDS_ON]->(b:Project) \
             WHERE a.name CONTAINS $proj \
             RETURN a.name AS src, b.name AS dst \
             ORDER BY src, dst LIMIT 10",
            &params,
        )
        .expect("edge Cypher query with param");
    assert!(
        !edge_res.is_empty(),
        "expected Project DEPENDS_ON edges matching 'ce-'"
    );

    // 4. Cypher query with custom scalar function (`ce_node_kind`).
    let fn_res = store
        .execute_sql(
            "SELECT ce_node_kind(kind) AS label, count(*) AS cnt \
             FROM nodes GROUP BY kind ORDER BY cnt DESC LIMIT 5",
            &BTreeMap::new(),
        )
        .expect("custom SQL function query");
    assert_eq!(fn_res.len(), 5);

    // 5. Symbol search (exact + filtered).
    let syms = store
        .find_symbols("GraphStore", Some("Type"), None, 10)
        .expect("find_symbols");
    assert!(
        !syms.is_empty(),
        "expected GraphStore symbol in live graph.db"
    );
    assert_eq!(syms[0].name, "GraphStore");
    assert_eq!(syms[0].kind, "Type");
    assert!(syms[0].score >= 0.95);

    // Filtered by project.
    let proj_syms = store
        .find_symbols("GraphStore", Some("Type"), Some("ce-storage"), 10)
        .expect("find_symbols with project_filter");
    assert!(
        !proj_syms.is_empty(),
        "expected GraphStore inside ce-storage project"
    );

    // 6. Variable-length Cypher traversal (`DEPENDS_ON*1..2`) with anchored start node.
    let mut varlen_params = BTreeMap::new();
    varlen_params.insert("anchor".to_string(), edge_res.rows[0][0].clone());
    let varlen_res = store
        .execute_cypher(
            "MATCH (a:Project {name: $anchor})-[:DEPENDS_ON*1..2]->(b:Project) \
             RETURN DISTINCT a.name AS src, b.name AS dst LIMIT 10",
            &varlen_params,
        )
        .expect("varlen Cypher query");
    assert!(
        !varlen_res.is_empty(),
        "expected variable-length Project DEPENDS_ON paths"
    );

    // 7. Read-only safety check.
    let write_err = store
        .execute_cypher("MATCH (n:Project) DELETE n", &BTreeMap::new())
        .unwrap_err();
    assert!(matches!(write_err, StorageError::ReadOnlyViolation(_)));
}

#[test]
fn read_write_open_wal_and_reopen_read_only() {
    let temp_dir = std::env::temp_dir().join("ce-storage-test");
    let db_path = temp_dir.join(format!("test_v7_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&db_path);

    {
        let rw = GraphStore::open(&db_path).expect("open read-write");
        assert_eq!(rw.schema_version(), CURRENT_SCHEMA_VERSION);
        assert!(!rw.is_read_only());
        assert_eq!(rw.db_path(), Some(db_path.as_path()));
    }

    {
        let ro = GraphStore::open_read_only(&db_path).expect("reopen read-only");
        assert_eq!(ro.schema_version(), CURRENT_SCHEMA_VERSION);
        assert!(ro.is_read_only());
        let (nodes, edges) = ro.get_graph_counts().expect("counts");
        assert_eq!((nodes, edges), (0, 0));
    }

    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_file(db_path.with_extension("db-wal"));
    let _ = std::fs::remove_file(db_path.with_extension("db-shm"));
}

#[test]
fn compact_fts_write_search_and_incremental_patch() {
    use ce_ontology::{NodeKind, RelationshipKind};
    use ce_storage::{
        FileRegistryEntry, GraphEdgeRecord, GraphNodeRecord, SqliteGraphWriter,
    };

    let temp_dir = std::env::temp_dir().join("ce-storage-fts-test");
    let db_path = temp_dir.join(format!("fts_compact_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&db_path);

    let nodes = vec![
        GraphNodeRecord {
            id: "ws:f:src/orders.rs",
            kind: NodeKind::File,
            name: "orders.rs",
            path: Some("src/orders.rs"),
            file_path: Some("src/orders.rs"),
            properties_json: "{}".to_owned(),
        },
        GraphNodeRecord {
            id: "ws:sym:src/orders.rs:Type:OrderService",
            kind: NodeKind::Type,
            name: "OrderService",
            path: Some("src/orders.rs"),
            file_path: Some("src/orders.rs"),
            properties_json: r#"{"start_line":5}"#.to_owned(),
        },
        GraphNodeRecord {
            id: "ws:sym:src/orders.rs:Function:CreateOrder",
            kind: NodeKind::Function,
            name: "CreateOrder",
            path: Some("src/orders.rs"),
            file_path: Some("src/orders.rs"),
            properties_json: r#"{"start_line":12}"#.to_owned(),
        },
    ];
    let edges = vec![GraphEdgeRecord {
        from_id: "ws:sym:src/orders.rs:Type:OrderService",
        to_id: "ws:sym:src/orders.rs:Function:CreateOrder",
        kind: RelationshipKind::HasMethod,
        properties_json: "{}".to_owned(),
    }];
    let registry = vec![FileRegistryEntry {
        relative_path: "src/orders.rs".to_owned(),
        content_hash: "abc".to_owned(),
        last_modified_utc: "100".to_owned(),
        size_bytes: 200,
        project_path: ".".to_owned(),
    }];

    SqliteGraphWriter::write_atomic(&db_path, &temp_dir, &nodes, &edges, &registry)
        .expect("write_atomic");

    {
        let ro = GraphStore::open_read_only(&db_path).expect("open_read_only");
        assert_eq!(
            ro.get_metadata("fts_mode").expect("fts_mode").as_deref(),
            Some("contentless_nid")
        );

        // Verify trigram substring match via compact FTS5
        let hits = ro
            .find_symbols("CreateOrd", None, None, 10)
            .expect("find_symbols");
        assert!(
            hits.iter().any(|h| h.full_name == "OrderService.CreateOrder"),
            "expected OrderService.CreateOrder in FTS hits, got: {hits:?}"
        );

        // Verify File keeps `path`, while non-container Function deduplicated `path == file_path`
        let path_check = ro
            .execute_sql(
                "SELECT id, path, file_path FROM nodes ORDER BY nid",
                &BTreeMap::new(),
            )
            .expect("path_check");
        assert_eq!(path_check.rows[0][1], serde_json::json!("src/orders.rs"));
        assert!(path_check.rows[2][1].is_null());
        assert_eq!(path_check.rows[2][2], serde_json::json!("src/orders.rs"));
    }

    // Incremental patch: replace src/orders.rs with PaymentProcessor.ProcessRefund
    let patched_nodes = vec![
        GraphNodeRecord {
            id: "ws:f:src/orders.rs",
            kind: NodeKind::File,
            name: "orders.rs",
            path: Some("src/orders.rs"),
            file_path: Some("src/orders.rs"),
            properties_json: "{}".to_owned(),
        },
        GraphNodeRecord {
            id: "ws:sym:src/orders.rs:Function:ProcessRefund",
            kind: NodeKind::Function,
            name: "ProcessRefund",
            path: Some("src/orders.rs"),
            file_path: Some("src/orders.rs"),
            properties_json: r#"{"start_line":20}"#.to_owned(),
        },
    ];
    SqliteGraphWriter::apply_incremental_patch(
        &db_path,
        &["src/orders.rs".to_owned()],
        &patched_nodes,
        &[],
        &registry,
    )
    .expect("apply_incremental_patch");

    {
        let ro = GraphStore::open_read_only(&db_path).expect("reopen after patch");
        let old_hits = ro
            .find_symbols("CreateOrd", None, None, 10)
            .expect("old query");
        assert!(
            old_hits.is_empty(),
            "stale FTS entry should be removed after incremental patch, got: {old_hits:?}"
        );
        let new_hits = ro
            .find_symbols("ProcessRef", None, None, 10)
            .expect("new query");
        assert!(
            new_hits.iter().any(|h| h.name == "ProcessRefund"),
            "new FTS entry should be searchable after incremental patch, got: {new_hits:?}"
        );
    }

    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_file(db_path.with_extension("db-wal"));
    let _ = std::fs::remove_file(db_path.with_extension("db-shm"));
}
