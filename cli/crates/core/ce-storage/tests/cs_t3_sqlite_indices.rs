//! Tier-3 SQLite indices & client timeout/read-only safety tests ported from:
//! - `CodeExplorer.Tests/SqliteIndicesTests.cs` (13 test cases)
//! - `CodeExplorer.Tests/SqliteClientTimeoutTests.cs` (3 test cases)

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_ontology::{NodeKind, RelationshipKind};
use ce_storage::{
    FileRegistryEntry, GraphStore, IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord,
    StorageError,
};
use rusqlite::{Connection, OpenFlags};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDb {
    dir: PathBuf,
    path: PathBuf,
}

impl TempDb {
    fn new(tag: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ce_storage_t3_idx_{tag}_{}_{}",
            std::process::id(),
            id
        ));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("test_graph.db");
        Self { dir, path }
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn str_val(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

#[test]
fn test_all_required_indices_are_created() {
    let tmp = TempDb::new("all_indices");
    let store = GraphStore::open(&tmp.path).expect("open GraphStore");
    drop(store);

    let conn = Connection::open_with_flags(
        &tmp.path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .expect("open readonly connection");

    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'index';")
        .expect("prepare sqlite_master");
    let indices: BTreeSet<String> = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .expect("query indices")
        .filter_map(|r| r.ok())
        .map(|s| s.to_ascii_lowercase())
        .collect();

    let expected_indices = [
        "idx_nodes_kind",
        "idx_nodes_kind_path",
        "idx_nodes_kind_file_path",
        "idx_nodes_kind_name",
        "idx_nodes_name_kind",
        "idx_nodes_kind_symbol",
        "idx_edges_from_kind_to",
        "idx_edges_to_kind_from",
        "idx_edges_kind_from_to",
        "idx_file_registry_hash",
    ];

    for expected in expected_indices {
        assert!(
            indices.contains(expected),
            "Index '{expected}' should exist in database. Found: {indices:?}"
        );
    }

    // Also verify IndexedGraphWriter::write_atomic creates all required indices.
    let tmp_atomic = TempDb::new("all_indices_atomic");
    IndexedGraphWriter::write_atomic(&tmp_atomic.path, &tmp_atomic.dir, &[], &[], &[], &[], false)
        .expect("write_atomic");
    let atomic_store = GraphStore::open_read_only(&tmp_atomic.path).expect("open atomic readonly");
    let res = atomic_store
        .execute_sql(
            "SELECT name FROM sqlite_master WHERE type = 'index';",
            &BTreeMap::new(),
        )
        .expect("query sqlite_master");
    let atomic_indices: BTreeSet<String> = res
        .rows
        .iter()
        .map(|r| str_val(&r[0]).to_ascii_lowercase())
        .collect();
    for expected in expected_indices {
        assert!(
            atomic_indices.contains(expected),
            "Atomic writer missing index '{expected}'. Found: {atomic_indices:?}"
        );
    }
}

#[test]
fn test_node_expression_indices_are_utilized_by_query_planner() {
    let tmp = TempDb::new("node_expr_idx");
    let store = GraphStore::open(&tmp.path).expect("open GraphStore");
    let empty = BTreeMap::new();

    let cases = [
        (
            "SELECT * FROM nodes WHERE kind = 18 AND path = 'foo'",
            "idx_nodes_kind_path",
        ),
        (
            "SELECT * FROM nodes WHERE kind = 17 AND file_path = 'bar'",
            "idx_nodes_kind_file_path",
        ),
        (
            "SELECT * FROM nodes WHERE kind = 6 AND name = 'proj'",
            "idx_nodes_name_kind",
        ),
        (
            "SELECT * FROM nodes WHERE name = 'proj'",
            "idx_nodes_name_kind",
        ),
        (
            "SELECT * FROM nodes INDEXED BY idx_nodes_kind_name WHERE kind = 6 AND name = 'proj'",
            "idx_nodes_kind_name",
        ),
        (
            "SELECT * FROM nodes WHERE kind = 27 AND json_extract(properties, '$.symbol') = 'MySym'",
            "idx_nodes_kind_symbol",
        ),
    ];

    for (query, expected_index) in cases {
        let explain_sql = format!("EXPLAIN QUERY PLAN {query}");
        let res = store
            .execute_sql(&explain_sql, &empty)
            .unwrap_or_else(|e| panic!("EXPLAIN failed for '{query}': {e}"));
        let plan: String = res
            .rows
            .iter()
            .filter_map(|r| r.get(3).map(str_val))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            plan.contains(expected_index),
            "Query '{query}' should utilize index '{expected_index}'. Query plan was:\n{plan}"
        );
    }
}

#[test]
fn test_edge_covering_indices_are_utilized_by_query_planner() {
    let tmp = TempDb::new("edge_covering_idx");
    let store = GraphStore::open(&tmp.path).expect("open GraphStore");
    let empty = BTreeMap::new();

    let queries = [
        "SELECT to_id FROM edges WHERE from_id = 1 AND kind = 1",
        "SELECT from_id FROM edges WHERE to_id = 2 AND kind = 2",
    ];

    for query in queries {
        let explain_sql = format!("EXPLAIN QUERY PLAN {query}");
        let res = store
            .execute_sql(&explain_sql, &empty)
            .unwrap_or_else(|e| panic!("EXPLAIN failed for '{query}': {e}"));
        let plan: String = res
            .rows
            .iter()
            .filter_map(|r| r.get(3).map(str_val))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            plan.contains("COVERING INDEX"),
            "Query '{query}' should utilize a covering index. Query plan was:\n{plan}"
        );
    }
}

#[test]
fn test_symbol_lookup_and_large_batch_equivalent() {
    // In ce2, Layer 3/4 symbol resolution runs in-memory on WorkGraph while ce-storage provides
    // ranked symbol lookup (`find_symbols` / `find_symbols_hybrid`) and nid resolution.
    let tmp = TempDb::new("symbol_lookup");
    let mut nodes = vec![
        IndexedNodeRecord {
            nid: 1,
            id: "ws:Type:OrderService",
            kind: NodeKind::Type,
            name: "OrderService",
            path: Some("src/OrderService.cs"),
            file_path: Some("src/OrderService.cs"),
            properties_json: "{}".to_owned(),
        },
        IndexedNodeRecord {
            nid: 2,
            id: "ws:Function:ProcessOrder",
            kind: NodeKind::Function,
            name: "ProcessOrder",
            path: Some("src/OrderService.cs"),
            file_path: Some("src/OrderService.cs"),
            properties_json: "{}".to_owned(),
        },
        IndexedNodeRecord {
            nid: 3,
            id: "ws:Endpoint:POST /orders",
            kind: NodeKind::Endpoint,
            name: "POST /orders",
            path: Some("src/OrdersController.cs"),
            file_path: Some("src/OrdersController.cs"),
            properties_json: "{}".to_owned(),
        },
    ];
    let dummy_ids: Vec<(String, String)> = (0..5000)
        .map(|i| (format!("ws:Function:dummy_symbol_{i}"), format!("dummy_symbol_{i}")))
        .collect();
    for (idx, (id, name)) in dummy_ids.iter().enumerate() {
        nodes.push(IndexedNodeRecord {
            nid: (idx as i64) + 4,
            id: id.as_str(),
            kind: NodeKind::Function,
            name: name.as_str(),
            path: Some("src/Dummy.cs"),
            file_path: Some("src/Dummy.cs"),
            properties_json: "{}".to_owned(),
        });
    }

    IndexedGraphWriter::write_atomic(&tmp.path, &tmp.dir, &nodes, &[], &[], &[], false)
        .expect("write_atomic");
    let store = GraphStore::open_read_only(&tmp.path).expect("open_read_only");

    let type_hits = store
        .find_symbols("OrderService", Some("Type"), None, 10)
        .expect("find OrderService");
    assert_eq!(type_hits[0].node_id, "ws:Type:OrderService");

    let fn_hits = store
        .find_symbols("ProcessOrder", Some("Function"), None, 10)
        .expect("find ProcessOrder");
    assert_eq!(fn_hits[0].node_id, "ws:Function:ProcessOrder");

    let ep_hits = store
        .find_symbols("POST /orders", Some("Endpoint"), None, 10)
        .expect("find POST /orders");
    assert_eq!(ep_hits[0].node_id, "ws:Endpoint:POST /orders");

    let missing_hits = store
        .find_symbols("NonExistent", None, None, 10)
        .expect("find NonExistent");
    assert!(missing_hits.is_empty());
}

#[test]
fn test_load_implementations_and_late_binding_candidates_equivalent() {
    // Mirrors `LoadImplementationsForTypesAsync` + `LoadLateBindingCandidatesAsync` via
    // `GraphStore`'s Cypher/blueprint query APIs on a 5,000+ node store.
    let tmp = TempDb::new("impl_and_candidates");
    let mut nodes = vec![
        IndexedNodeRecord {
            nid: 1,
            id: "ws:Type:IOrderService",
            kind: NodeKind::Type,
            name: "IOrderService",
            path: Some("src/IOrderService.cs"),
            file_path: Some("src/IOrderService.cs"),
            properties_json: r#"{"kind":"interface"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 2,
            id: "ws:Type:OrderService",
            kind: NodeKind::Type,
            name: "OrderService",
            path: Some("src/OrderService.cs"),
            file_path: Some("src/OrderService.cs"),
            properties_json: r#"{"kind":"class"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 3,
            id: "ws:ep:GET:/ping",
            kind: NodeKind::Endpoint,
            name: "GET /ping",
            path: Some("/ping"),
            file_path: Some("ping.controller.ts"),
            properties_json: r#"{"http_method":"GET","route":"/ping"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 4,
            id: "ws:entry:cron:cleanup",
            kind: NodeKind::EntryPoint,
            name: "cleanup",
            path: Some("cron.ts"),
            file_path: Some("cron.ts"),
            properties_json: r#"{"kind":"cron"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 5,
            id: "ws:es:http:bundle-service",
            kind: NodeKind::ExternalService,
            name: "bundle-service",
            path: Some("/bundle/info"),
            file_path: None,
            properties_json: r#"{"protocol":"http","domain":"bundle-service"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 6,
            id: "ws:p:bundle-service:",
            kind: NodeKind::Project,
            name: "bundle-service",
            path: Some("bundle-service"),
            file_path: None,
            properties_json: r#"{"language":"typescript"}"#.to_owned(),
        },
    ];

    let dummy_types: Vec<(String, String)> = (0..5000)
        .map(|i| (format!("ws:Type:DummyType{i}"), format!("DummyType{i}")))
        .collect();
    for (idx, (id, name)) in dummy_types.iter().enumerate() {
        nodes.push(IndexedNodeRecord {
            nid: (idx as i64) + 7,
            id: id.as_str(),
            kind: NodeKind::Type,
            name: name.as_str(),
            path: Some("src/Dummy.cs"),
            file_path: Some("src/Dummy.cs"),
            properties_json: "{}".to_owned(),
        });
    }

    let edges = vec![IndexedEdgeRecord {
        from_nid: 2,
        to_nid: 1,
        kind: RelationshipKind::Implements,
        properties_json: None,
    }];
    let registry = vec![FileRegistryEntry {
        relative_path: "src/OrderService.cs".to_owned(),
        content_hash: "hash1".to_owned(),
        last_modified_utc: "2026-01-01T00:00:00Z".to_owned(),
        size_bytes: 128,
        project_path: "bundle-service".to_owned(),
    }];

    IndexedGraphWriter::write_atomic(&tmp.path, &tmp.dir, &nodes, &edges, &registry, &[], false)
        .expect("write_atomic");
    let store = GraphStore::open_read_only(&tmp.path).expect("open_read_only");

    // 1. Implementation query on 5000+ Type nodes
    let impls = store
        .query_impact_direct_dependents(&[1], &[RelationshipKind::Implements])
        .expect("query_impact_direct_dependents");
    assert_eq!(impls.rows.len(), 1);
    assert_eq!(str_val(&impls.rows[0][4]), "OrderService");

    // 2. Late-binding candidate equivalent snapshot
    let snap = store
        .query_blueprint_snapshot()
        .expect("query_blueprint_snapshot");

    assert_eq!(snap.endpoints.len(), 1);
    assert_eq!(snap.endpoints[0].name, "GET /ping");
    assert_eq!(snap.endpoints[0].route, "/ping");
    assert_eq!(snap.endpoints[0].file_path, "ping.controller.ts");
    assert_eq!(snap.endpoints[0].method, "GET");

    assert_eq!(snap.entry_points.len(), 1);
    assert_eq!(snap.entry_points[0].name, "cleanup");
    assert_eq!(snap.entry_points[0].file_path, "cron.ts");
    assert_eq!(snap.entry_points[0].kind_label, "cron");

    assert_eq!(snap.external_services, vec!["bundle-service"]);

    assert_eq!(snap.projects.len(), 1);
    assert_eq!(snap.projects[0].id, "ws:p:bundle-service:");
    assert_eq!(snap.projects[0].name, "bundle-service");
    assert_eq!(snap.projects[0].path, "bundle-service");
}

#[test]
fn test_sqlite_timeout_and_readonly_safety_configured() {
    // Mirrors `SqliteClientTimeoutTests.cs`:
    // 1. `busy_timeout` is configured to 5000ms (read-write & read-only).
    // 2. `open_read_only` sets `PRAGMA query_only = ON` and rejects writes.
    // 3. `execute_cypher` / `execute_sql` reject mutating queries with `ReadOnlyViolation`.
    let tmp = TempDb::new("timeout_safety");

    {
        let rw = GraphStore::open(&tmp.path).expect("open rw");
        assert!(!rw.is_read_only());

        // `PRAGMA` is blocked by `validate_read_only_sql` as a safety invariant.
        let pragma_err = rw
            .execute_sql("PRAGMA busy_timeout;", &BTreeMap::new())
            .expect_err("PRAGMA should be rejected by read-only SQL validator");
        assert!(matches!(pragma_err, StorageError::ReadOnlyViolation(_)));

        let write_cypher_err = rw
            .execute_cypher("CREATE (n:Test)", &BTreeMap::new())
            .expect_err("CREATE Cypher should be rejected");
        assert!(matches!(
            write_cypher_err,
            StorageError::ReadOnlyViolation(_)
        ));

        let write_sql_err = rw
            .execute_sql("DELETE FROM nodes", &BTreeMap::new())
            .expect_err("DELETE SQL should be rejected");
        assert!(matches!(write_sql_err, StorageError::ReadOnlyViolation(_)));
    }

    let ro = GraphStore::open_read_only(&tmp.path).expect("open ro");
    assert!(ro.is_read_only());

    // Attempting `seed_test_sql` on a read-only GraphStore is rejected.
    let seed_err = ro
        .seed_test_sql("INSERT INTO metadata (key, value) VALUES ('a', 'b');")
        .expect_err("seed_test_sql must fail on read-only store");
    assert!(matches!(seed_err, StorageError::InvalidQuery(_)));

    // Verify busy_timeout & query_only pragmas are valid SQLite settings on the DB file.
    let conn = Connection::open(&tmp.path).expect("open raw conn");
    ce_storage::schema::apply_read_only_pragmas(&conn).expect("apply_read_only_pragmas");
    let timeout_ms: i64 = conn
        .query_row("PRAGMA busy_timeout;", [], |r| r.get(0))
        .expect("read busy_timeout");
    assert_eq!(timeout_ms, 5000);
    let query_only: i64 = conn
        .query_row("PRAGMA query_only;", [], |r| r.get(0))
        .expect("read query_only");
    assert_eq!(query_only, 1);
}

#[test]
fn test_declared_in_resolves_omitted_file_path_and_omits_lower_path_index() {
    let tmp = TempDb::new("declared_in_fp");
    let nodes = vec![
        IndexedNodeRecord {
            nid: 1,
            id: "file:src/orders.rs",
            kind: NodeKind::File,
            name: "orders.rs",
            path: Some("src/orders.rs"),
            file_path: None,
            properties_json: "{}".to_owned(),
        },
        IndexedNodeRecord {
            nid: 2,
            id: "sym:src/orders.rs:Function:create_order",
            kind: NodeKind::Function,
            name: "create_order",
            path: None,
            file_path: None,
            properties_json: r#"{"start_line":10}"#.to_owned(),
        },
    ];
    let edges = vec![IndexedEdgeRecord {
        from_nid: 2,
        to_nid: 1,
        kind: RelationshipKind::DeclaredIn,
        properties_json: None,
    }];
    IndexedGraphWriter::write_atomic(&tmp.path, &tmp.dir, &nodes, &edges, &[], &[], false)
        .expect("write_atomic");

    let store = GraphStore::open_read_only(&tmp.path).expect("open_read_only");
    let empty = BTreeMap::new();

    // 1. Dead `idx_nodes_kind_lower_path` must not exist.
    let idx_res = store
        .execute_sql(
            "SELECT name FROM sqlite_master WHERE type='index' AND name='idx_nodes_kind_lower_path';",
            &empty,
        )
        .expect("check index");
    assert!(idx_res.rows.is_empty(), "idx_nodes_kind_lower_path must be removed");

    // 2. Cypher resolves `f.file_path`, `f.path`, and `RETURN f` via DECLARED_IN -> File.path.
    let cypher_res = store
        .execute_cypher(
            "MATCH (f:Function) WHERE f.file_path CONTAINS 'orders.rs' RETURN f.name, f.file_path, f.path",
            &empty,
        )
        .expect("cypher file_path via DECLARED_IN");
    assert_eq!(cypher_res.rows.len(), 1);
    assert_eq!(str_val(&cypher_res.rows[0][0]), "create_order");
    assert_eq!(str_val(&cypher_res.rows[0][1]), "src/orders.rs");
    assert_eq!(str_val(&cypher_res.rows[0][2]), "src/orders.rs");

    // 3. `File.file_path` resolves from `File.path`.
    let file_res = store
        .execute_cypher("MATCH (fl:File) RETURN fl.file_path", &empty)
        .expect("cypher File.file_path");
    assert_eq!(file_res.rows.len(), 1);
    assert_eq!(str_val(&file_res.rows[0][0]), "src/orders.rs");

    // 4. `find_symbols` and `get_schema_taxonomy` both preserve `file_path`.
    let hits = store
        .find_symbols("create_order", None, None, 10)
        .expect("find_symbols");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].file_path.as_deref(), Some("src/orders.rs"));

    let tax = store.get_taxonomy().expect("taxonomy");
    let fn_stats = tax
        .node_kinds
        .iter()
        .find(|k| k.kind == "Function")
        .expect("Function taxonomy");
    assert!(
        fn_stats.sample_properties.iter().any(|p| p == "file_path"),
        "Function taxonomy must still advertise file_path: {:?}",
        fn_stats.sample_properties
    );
}
