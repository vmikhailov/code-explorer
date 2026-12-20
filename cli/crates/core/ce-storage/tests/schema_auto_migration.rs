//! Integration tests for exclusive-locked automatic SQLite `graph.db` schema conversion
//! (`v1..v6` -> `v7` -> `v8` -> `v9`) on [`GraphStore::open_read_only`] and [`GraphStore::open`].

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};

use ce_ontology::{NodeKind, RelationshipKind};
use ce_storage::{GraphStore, CURRENT_SCHEMA_VERSION};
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
            "ce_storage_auto_migrate_{tag}_{}_{}",
            std::process::id(),
            id
        ));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("graph.db");
        Self { dir, path }
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Seeds a genuine `v7` database (`PRAGMA user_version = 7`) where closed ontology enums
/// (`Function.kind`, `Function.visibility`, `Type.kind`, `CallLiteral.role`, `Parameter.nature`,
/// `Endpoint.protocol`, `Table.sensitivity`, `PassesLiteral.role`) are persisted as text strings,
/// and optional absent fields (`Parameter.nature = None`) are omitted from JSONB.
fn create_v7_string_enum_db(path: &std::path::Path) {
    let conn = Connection::open(path).expect("open raw v7 db");
    conn.execute_batch(
        r#"
        PRAGMA journal_mode = WAL;
        CREATE TABLE nodes (
            nid INTEGER PRIMARY KEY,
            id TEXT NOT NULL,
            kind INTEGER NOT NULL,
            name TEXT,
            path TEXT,
            file_path TEXT,
            properties JSONB NOT NULL
        );
        CREATE TABLE edges (
            from_id INTEGER NOT NULL,
            to_id INTEGER NOT NULL,
            kind INTEGER NOT NULL,
            properties JSONB
        );
        CREATE TABLE file_registry (
            relative_path TEXT PRIMARY KEY,
            content_hash TEXT NOT NULL,
            last_modified_utc TEXT NOT NULL,
            size_bytes INTEGER NOT NULL DEFAULT -1,
            project_path TEXT NOT NULL
        );
        CREATE TABLE metadata (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
        CREATE TABLE intents (
            file_path TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            file_id TEXT NOT NULL,
            content_hash TEXT NOT NULL,
            last_modified_utc TEXT NOT NULL,
            domain TEXT,
            layer TEXT,
            pattern TEXT,
            operation_type TEXT,
            capability_tag TEXT,
            intent_summary TEXT,
            target_entities TEXT,
            emitted_events TEXT,
            is_pure_domain INTEGER,
            error_count INTEGER DEFAULT 0,
            last_error TEXT,
            analyzed_at_utc TEXT
        );
        CREATE UNIQUE INDEX idx_nodes_id ON nodes(id);
        CREATE INDEX idx_nodes_kind ON nodes(kind);
        CREATE UNIQUE INDEX idx_edges_from_kind_to ON edges(from_id, kind, to_id);
        CREATE INDEX idx_edges_kind_from_to ON edges(kind, from_id, to_id);
        "#,
    )
    .expect("create v7 tables");

    conn.execute(
        "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES (?1, ?2, ?3, ?4, NULL, ?5, jsonb(?6))",
        rusqlite::params![
            1_i64,
            "type:OrderService",
            NodeKind::Type.id(),
            "OrderService",
            "src/OrderService.cs",
            r#"{"kind":"Class","symbol":"Orders.OrderService","visibility":"Public"}"#
        ],
    )
    .unwrap();

    conn.execute(
        "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES (?1, ?2, ?3, ?4, NULL, ?5, jsonb(?6))",
        rusqlite::params![
            2_i64,
            "fn:ProcessOrder",
            NodeKind::Function.id(),
            "ProcessOrder",
            "src/OrderService.cs",
            // Note: `visibility` intentionally omitted to verify `jsonb_set` never injects `"visibility": null`!
            r#"{"kind":"Method","symbol":"Orders.OrderService.ProcessOrder"}"#
        ],
    )
    .unwrap();

    conn.execute(
        "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES (?1, ?2, ?3, ?4, NULL, ?5, jsonb(?6))",
        rusqlite::params![
            3_i64,
            "lit:tier",
            NodeKind::CallLiteral.id(),
            "VIP_TIER",
            "src/OrderService.cs",
            r#"{"kind":"String","role":"Business","value":"VIP_TIER"}"#
        ],
    )
    .unwrap();

    conn.execute(
        "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES (?1, ?2, ?3, ?4, NULL, ?5, jsonb(?6))",
        rusqlite::params![
            4_i64,
            "param:plain",
            NodeKind::Parameter.id(),
            "orderId",
            "src/OrderService.cs",
            // Optional `nature` omitted
            r#"{"position":0}"#
        ],
    )
    .unwrap();

    conn.execute(
        "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES (?1, ?2, ?3, ?4, NULL, ?5, jsonb(?6))",
        rusqlite::params![
            5_i64,
            "tbl:customers",
            NodeKind::Table.id(),
            "customers",
            "db/schema.sql",
            r#"{"sensitivity":"Pii"}"#
        ],
    )
    .unwrap();

    conn.execute(
        "INSERT INTO edges (from_id, to_id, kind, properties) VALUES (?1, ?2, ?3, jsonb(?4))",
        rusqlite::params![
            2_i64,
            3_i64,
            RelationshipKind::PassesLiteral.id(),
            r#"{"role":"Business"}"#
        ],
    )
    .unwrap();

    conn.execute_batch("PRAGMA user_version = 7;")
        .expect("set user_version = 7");
}

#[test]
fn open_read_only_auto_migrates_v7_to_current_and_encodes_numeric_enums() {
    let tmp = TempDb::new("v7_to_v9");
    create_v7_string_enum_db(&tmp.path);

    let store = GraphStore::open_read_only(&tmp.path).expect("transparently migrate v7 -> current");
    assert_eq!(store.schema_version(), CURRENT_SCHEMA_VERSION);

    let empty = BTreeMap::new();

    // 1. Verify raw stored JSONB enum properties were converted from 'text' to 'integer'
    let raw_types = store
        .execute_sql(
            "SELECT json_type(properties, '$.kind'), json_type(properties, '$.visibility') \
             FROM nodes WHERE id = 'type:OrderService'",
            &empty,
        )
        .expect("check type props");
    assert_eq!(raw_types.rows[0][0], serde_json::json!("integer"));
    assert_eq!(raw_types.rows[0][1], serde_json::json!("integer"));

    // 2. Verify omitted optional fields (`visibility` on fn:ProcessOrder, `nature` on param:plain)
    // remain absent (`NULL` json_type) rather than polluted with JSON `null`
    let omitted_check = store
        .execute_sql(
            "SELECT json_type(properties, '$.kind'), json_type(properties, '$.visibility') \
             FROM nodes WHERE id = 'fn:ProcessOrder'",
            &empty,
        )
        .expect("check omitted visibility");
    assert_eq!(omitted_check.rows[0][0], serde_json::json!("integer"));
    assert!(omitted_check.rows[0][1].is_null());

    let edge_type = store
        .execute_sql(
            "SELECT json_type(properties, '$.role') FROM edges WHERE from_id = 2 AND to_id = 3",
            &empty,
        )
        .expect("check edge enum");
    assert_eq!(edge_type.rows[0][0], serde_json::json!("integer"));

    // 3. Verify typed Cypher enum queries & human-readable RETURN decoding work end-to-end
    let cypher = store
        .execute_cypher(
            "MATCH (f:Function)-[:PASSES_LITERAL]->(l:CallLiteral) \
             WHERE f.kind = FunctionKind.Method AND l.role = LiteralRole.Business \
             RETURN f.name, f.kind, l.role",
            &empty,
        )
        .expect("cypher enum query");
    assert_eq!(cypher.rows.len(), 1);
    assert_eq!(cypher.rows[0][0], serde_json::json!("ProcessOrder"));
    assert_eq!(cypher.rows[0][1], serde_json::json!("method"));
    assert_eq!(cypher.rows[0][2], serde_json::json!("Business"));

    // 4. Verify raw disk PRAGMA user_version was bumped
    drop(store);
    let raw = Connection::open_with_flags(
        &tmp.path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .unwrap();
    let disk_ver: i32 = raw.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(disk_ver, CURRENT_SCHEMA_VERSION);
}

#[test]
fn open_read_only_auto_migrates_legacy_pre_v7_string_schema_and_builds_fts() {
    let tmp = TempDb::new("v5_to_v9");
    {
        let conn = Connection::open(&tmp.path).expect("open raw v5 db");
        conn.execute_batch(
            r#"
            CREATE TABLE nodes (
                id TEXT PRIMARY KEY,
                kind TEXT NOT NULL,
                properties TEXT NOT NULL
            );
            CREATE TABLE edges (
                from_id TEXT NOT NULL,
                to_id TEXT NOT NULL,
                kind TEXT NOT NULL,
                properties TEXT NOT NULL
            );
            INSERT INTO nodes (id, kind, properties) VALUES
                ('svc:orders', 'Service', '{"name":"OrdersService","path":"src/Orders"}'),
                ('fn:create', 'Function', '{"name":"CreateOrderInvoice","file_path":"src/Orders/Invoice.cs","kind":"Method","visibility":"Public"}');
            INSERT INTO edges (from_id, to_id, kind, properties) VALUES
                ('svc:orders', 'fn:create', 'CONTAINS', '{}');
            PRAGMA user_version = 5;
            "#,
        )
        .expect("seed v5 schema");
    }

    let store = GraphStore::open_read_only(&tmp.path).expect("auto-migrate v5 -> current");
    assert_eq!(store.schema_version(), CURRENT_SCHEMA_VERSION);

    let res = store
        .execute_cypher(
            "MATCH (s:Service)-[:CONTAINS]->(f:Function) \
             WHERE f.kind = FunctionKind.Method \
             RETURN s.name, f.name, f.file_path",
            &BTreeMap::new(),
        )
        .expect("query migrated v5 graph");
    assert_eq!(res.rows.len(), 1);
    assert_eq!(res.rows[0][0], serde_json::json!("OrdersService"));
    assert_eq!(res.rows[0][1], serde_json::json!("CreateOrderInvoice"));
    assert_eq!(res.rows[0][2], serde_json::json!("src/Orders/Invoice.cs"));

    // Compact FTS5 trigram index was also built during migration
    let hits = store
        .find_symbols("OrderInvoic", None, None, 10)
        .expect("find_symbols via migrated FTS5");
    assert!(
        hits.iter().any(|h| h.name == "CreateOrderInvoice"),
        "expected CreateOrderInvoice in FTS5 results, got: {hits:?}"
    );
}

#[test]
fn concurrent_open_read_only_on_outdated_db_locks_cleanly_without_sqlite_busy() {
    let tmp = TempDb::new("concurrent_v7");
    create_v7_string_enum_db(&tmp.path);

    let threads = 8;
    let barrier = Arc::new(Barrier::new(threads));
    let db_path = Arc::new(tmp.path.clone());

    let handles: Vec<_> = (0..threads)
        .map(|_| {
            let b = Arc::clone(&barrier);
            let p = Arc::clone(&db_path);
            std::thread::spawn(move || {
                b.wait();
                let store = GraphStore::open_read_only(p.as_path())
                    .expect("concurrent open_read_only must wait on exclusive lock and succeed");
                assert_eq!(store.schema_version(), CURRENT_SCHEMA_VERSION);
                let (nodes, edges) = store.get_graph_counts().expect("counts");
                assert_eq!(nodes, 5);
                assert_eq!(edges, 1);
            })
        })
        .collect();

    for h in handles {
        h.join().expect("thread panicked");
    }
}
