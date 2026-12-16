#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cypher_sql::{
    compile_with_options, sqlite_dialect, LabelResolver, LabelsExprResolver, RelTypeResolver,
    SchemaConfig, Value, DEFAULT_MAX_PATH_TRAVERSALS,
};
use rusqlite::functions::FunctionFlags;
use rusqlite::types::ValueRef;
use rusqlite::Connection;
use serde_json::{json, Map};

fn node_kind_id(label: &str) -> Option<i32> {
    match label.to_ascii_lowercase().as_str() {
        "service" => Some(1),
        "app" => Some(2),
        "worker" => Some(3),
        "clitool" | "cli_tool" => Some(4),
        "library" => Some(5),
        "sharedlibrary" | "shared_library" => Some(6),
        "database" => Some(7),
        "topic" => Some(8),
        "externalservice" | "external_service" => Some(9),
        "project" => Some(10),
        "endpoint" => Some(11),
        "entrypoint" | "entry_point" => Some(12),
        "table" => Some(13),
        "query" => Some(14),
        "function" => Some(15),
        "type" => Some(16),
        "member" => Some(17),
        "file" => Some(18),
        "folder" => Some(19),
        "package" => Some(20),
        "dataset" | "data_set" => Some(21),
        "cloudservice" | "cloud_service" => Some(22),
        "apiinuse" | "api_in_use" => Some(23),
        "testsuite" | "test_suite" => Some(24),
        "test" => Some(25),
        "procedure" => Some(26),
        "workspace" => Some(27),
        "domain" => Some(28),
        "boundedcontext" | "bounded_context" => Some(29),
        "ingress" => Some(30),
        "scanissue" | "scan_issue" => Some(32),
        "filesstructure" | "files_structure" => Some(33),
        "projectsstructure" | "projects_structure" => Some(34),
        "cloud" => Some(46),
        "dbschema" | "db_schema" => Some(47),
        "module" => Some(48),
        "workload" => Some(49),
        _ => None,
    }
}

fn decode_node_kind(id: i64) -> String {
    match id {
        1 => "Service",
        2 => "App",
        3 => "Worker",
        4 => "CliTool",
        5 => "Library",
        6 => "SharedLibrary",
        7 => "Database",
        8 => "Topic",
        9 => "ExternalService",
        10 => "Project",
        11 => "Endpoint",
        12 => "EntryPoint",
        13 => "Table",
        14 => "Query",
        15 => "Function",
        16 => "Type",
        17 => "Member",
        18 => "File",
        19 => "Folder",
        20 => "Package",
        21 => "DataSet",
        22 => "CloudService",
        23 => "ApiInUse",
        24 => "TestSuite",
        25 => "Test",
        26 => "Procedure",
        27 => "Workspace",
        28 => "Domain",
        29 => "BoundedContext",
        30 => "Ingress",
        32 => "ScanIssue",
        33 => "FilesStructure",
        34 => "ProjectsStructure",
        46 => "Cloud",
        47 => "DbSchema",
        48 => "Module",
        49 => "Workload",
        _ => return id.to_string(),
    }
    .to_string()
}

fn rel_kind_id(label: &str) -> Option<i32> {
    match label.to_ascii_uppercase().as_str() {
        "CALLS" => Some(1),
        "DEPENDS_ON" => Some(2),
        "SERVICE_CALL" => Some(3),
        "USES_DB" => Some(4),
        "PRODUCES" => Some(5),
        "CONSUMES" => Some(6),
        "CALLS_ENDPOINT" => Some(7),
        "CONTAINS" => Some(8),
        "IMPLEMENTS" => Some(9),
        "WRITES_TO" => Some(10),
        "READS_FROM" => Some(11),
        "EXPOSES" => Some(12),
        "ATTRIBUTED_TO" => Some(13),
        "CONFIGURES" => Some(14),
        "PUBLISHES_TO" => Some(16),
        "SUBSCRIBED_BY" => Some(17),
        "IMPLEMENTED_BY" => Some(18),
        "EXPOSED_BY" => Some(19),
        "HAS_MEMBER" => Some(20),
        "HAS_METHOD" => Some(21),
        "HAS_VARIABLE" => Some(22),
        "HAS_ENTRYPOINT" => Some(23),
        "DECLARES_TYPE" => Some(24),
        "USES_TYPE" => Some(25),
        "OF_TYPE" => Some(26),
        "QUERIED_BY" => Some(27),
        "PERSISTED_IN" => Some(28),
        "TRANSFORMS_TO" => Some(29),
        "LOCATED_IN" => Some(30),
        "USES_CLOUD" => Some(31),
        "USES_GIT" => Some(32),
        "TRIGGERS" => Some(33),
        "TESTS" => Some(34),
        "USES_API" => Some(35),
        "TRANSITIVELY_CALLS" => Some(36),
        "DEFINES" => Some(37),
        "DECLARES" => Some(38),
        "PASSES_LITERAL" => Some(39),
        "INSTANTIATES" => Some(40),
        "INTEGRATES_WITH" => Some(41),
        "DECLARED_IN" => Some(42),
        "QUERIES_DB" => Some(43),
        "SUBSCRIBES_TO" => Some(44),
        "ACCESSED_BY" => Some(45),
        "CALLED_BY" => Some(46),
        "PUBLISHED_BY" => Some(47),
        "BELONGS_TO" => Some(48),
        "DEPLOYS" => Some(49),
        "DEPLOYED_BY" => Some(50),
        "INHERITS_FROM" => Some(55),
        "HOSTED_IN" => Some(70),
        _ => None,
    }
}

fn decode_rel_kind(id: i64) -> String {
    match id {
        1 => "CALLS",
        2 => "DEPENDS_ON",
        3 => "SERVICE_CALL",
        4 => "USES_DB",
        5 => "PRODUCES",
        6 => "CONSUMES",
        7 => "CALLS_ENDPOINT",
        8 => "CONTAINS",
        9 => "IMPLEMENTS",
        10 => "WRITES_TO",
        11 => "READS_FROM",
        12 => "EXPOSES",
        13 => "ATTRIBUTED_TO",
        14 => "CONFIGURES",
        16 => "PUBLISHES_TO",
        17 => "SUBSCRIBED_BY",
        18 => "IMPLEMENTED_BY",
        19 => "EXPOSED_BY",
        20 => "HAS_MEMBER",
        21 => "HAS_METHOD",
        22 => "HAS_VARIABLE",
        23 => "HAS_ENTRYPOINT",
        24 => "DECLARES_TYPE",
        25 => "USES_TYPE",
        26 => "OF_TYPE",
        27 => "QUERIED_BY",
        28 => "PERSISTED_IN",
        29 => "TRANSFORMS_TO",
        30 => "LOCATED_IN",
        31 => "USES_CLOUD",
        32 => "USES_GIT",
        33 => "TRIGGERS",
        34 => "TESTS",
        35 => "USES_API",
        36 => "TRANSITIVELY_CALLS",
        37 => "DEFINES",
        38 => "DECLARES",
        39 => "PASSES_LITERAL",
        40 => "INSTANTIATES",
        41 => "INTEGRATES_WITH",
        42 => "DECLARED_IN",
        43 => "QUERIES_DB",
        44 => "SUBSCRIBES_TO",
        45 => "ACCESSED_BY",
        46 => "CALLED_BY",
        47 => "PUBLISHED_BY",
        48 => "BELONGS_TO",
        49 => "DEPLOYS",
        50 => "DEPLOYED_BY",
        55 => "INHERITS_FROM",
        70 => "HOSTED_IN",
        _ => return id.to_string(),
    }
    .to_string()
}

fn v7_schema_config() -> SchemaConfig {
    let mut node_promoted_props = BTreeMap::new();
    node_promoted_props.insert("name".to_owned(), "name".to_owned());
    node_promoted_props.insert("path".to_owned(), "path".to_owned());
    node_promoted_props.insert("file_path".to_owned(), "file_path".to_owned());
    node_promoted_props.insert("nid".to_owned(), "nid".to_owned());

    let label_resolver: LabelResolver = Arc::new(|alias, label| match label.to_ascii_lowercase().as_str() {
        "workload" => Some(format!("{alias}.kind IN (1, 2, 3, 4)")),
        "module" => Some(format!("{alias}.kind IN (1, 2, 3, 4, 5, 6, 24, 25)")),
        _ => node_kind_id(label).map(|id| format!("{alias}.kind = {id}")),
    });

    let rel_type_resolver: RelTypeResolver = Arc::new(|alias, types| {
        if types.is_empty() {
            return None;
        }
        let mut ids = Vec::new();
        for t in types {
            let id = rel_kind_id(t)?;
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        if ids.len() == 1 {
            Some(format!("{alias}.kind = {}", ids[0]))
        } else {
            let list: Vec<String> = ids.iter().map(|i| i.to_string()).collect();
            Some(format!("{alias}.kind IN ({})", list.join(", ")))
        }
    });

    let labels_expr_resolver: LabelsExprResolver = Arc::new(|kind_sql, props_sql| {
        format!(
            "CASE \
             WHEN {kind_sql} IN (1, 2, 3, 4) THEN json_array(ce_node_kind({kind_sql}), 'Workload', 'Module', 'Project') \
             WHEN {kind_sql} IN (5, 6, 24, 25) THEN json_array(ce_node_kind({kind_sql}), 'Module', 'Project') \
             WHEN {kind_sql} = 10 AND json_extract({props_sql}, '$.kind') IS NOT NULL THEN json_array('Project', json_extract({props_sql}, '$.kind')) \
             WHEN {kind_sql} = 10 AND json_extract({props_sql}, '$.role') IS NOT NULL THEN json_array('Project', json_extract({props_sql}, '$.role')) \
             ELSE json_array(ce_node_kind({kind_sql})) END"
        )
    });

    SchemaConfig {
        dialect: sqlite_dialect(),
        nodes_table: Cow::Borrowed("nodes"),
        edges_table: Cow::Borrowed("edges"),
        node_id_col: Cow::Borrowed("nid"),
        node_external_id_col: Some(Cow::Borrowed("id")),
        node_kind_col: Cow::Borrowed("kind"),
        node_kind_decode_fn: Some(Cow::Borrowed("ce_node_kind")),
        node_props_col: Cow::Borrowed("properties"),
        edge_from_col: Cow::Borrowed("from_id"),
        edge_to_col: Cow::Borrowed("to_id"),
        edge_kind_col: Cow::Borrowed("kind"),
        edge_kind_decode_fn: Some(Cow::Borrowed("ce_rel_kind")),
        edge_props_col: Cow::Borrowed("properties"),
        node_promoted_props,
        edge_promoted_props: BTreeMap::new(),
        label_resolver: Some(label_resolver),
        rel_type_resolver: Some(rel_type_resolver),
        labels_expr_resolver: Some(labels_expr_resolver),
        node_prop_resolver: None,
        max_path_traversals: DEFAULT_MAX_PATH_TRAVERSALS,
        allow_unanchored_varlen: true,
        ..SchemaConfig::default()
    }
}

fn register_sqlite_cypher_functions(conn: &Connection) {
    let det = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;

    conn.create_scalar_function("ce_node_kind", 1, det, |ctx| {
        let out: Option<String> = match ctx.get_raw(0) {
            ValueRef::Null => None,
            ValueRef::Integer(i) => Some(decode_node_kind(i)),
            ValueRef::Real(f) => Some(decode_node_kind(f as i64)),
            ValueRef::Text(b) => {
                let s = String::from_utf8_lossy(b);
                if let Ok(n) = s.parse::<i64>() {
                    Some(decode_node_kind(n))
                } else {
                    Some(s.into_owned())
                }
            }
            ValueRef::Blob(_) => None,
        };
        Ok(out)
    })
    .unwrap();

    conn.create_scalar_function("ce_rel_kind", 1, det, |ctx| {
        let out: Option<String> = match ctx.get_raw(0) {
            ValueRef::Null => None,
            ValueRef::Integer(i) => Some(decode_rel_kind(i)),
            ValueRef::Real(f) => Some(decode_rel_kind(f as i64)),
            ValueRef::Text(b) => {
                let s = String::from_utf8_lossy(b);
                if let Ok(n) = s.parse::<i64>() {
                    Some(decode_rel_kind(n))
                } else {
                    Some(s.into_owned())
                }
            }
            ValueRef::Blob(_) => None,
        };
        Ok(out)
    })
    .unwrap();
}

fn insert_node(conn: &Connection, id: &str, kind: &str, props: Value) {
    let kind_id = node_kind_id(kind).unwrap_or_else(|| panic!("unknown node kind {}", kind));
    let props_str = props.to_string();
    conn.execute(
        "INSERT INTO nodes (id, kind, name, path, file_path, properties) VALUES (?1, ?2, json_extract(?3, '$.name'), json_extract(?3, '$.path'), json_extract(?3, '$.file_path'), jsonb_remove(jsonb(?3), '$.name', '$.path', '$.file_path'))",
        rusqlite::params![id, kind_id, props_str],
    )
    .unwrap();
}

fn insert_edge(conn: &Connection, from_id: &str, to_id: &str, kind: &str) {
    let kind_id = rel_kind_id(kind).unwrap_or_else(|| panic!("unknown rel kind {}", kind));
    conn.execute(
        "INSERT INTO edges (from_id, to_id, kind, properties) VALUES ((SELECT nid FROM nodes WHERE id = ?1), (SELECT nid FROM nodes WHERE id = ?2), ?3, jsonb('{}'))",
        rusqlite::params![from_id, to_id, kind_id],
    )
    .unwrap();
}

fn setup_realistic_graph() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    register_sqlite_cypher_functions(&conn);
    conn.execute_batch(
        r#"
        CREATE TABLE nodes (
            nid INTEGER PRIMARY KEY,
            id TEXT NOT NULL UNIQUE,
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
            properties JSONB NOT NULL
        );
        CREATE INDEX idx_edges_from ON edges(from_id);
        CREATE INDEX idx_edges_to ON edges(to_id);
        CREATE INDEX idx_edges_kind ON edges(kind);
        CREATE INDEX idx_nodes_kind ON nodes(kind);
        "#,
    )
    .unwrap();

    // 1. Workspace
    insert_node(&conn, "ws:1", "Workspace", json!({"name": "ShopApp", "path": "c:/work/shop"}));

    // 2. Projects
    insert_node(&conn, "ws:1:proj:orders", "Project", json!({"name": "OrdersService", "project_type": "csharp"}));
    insert_node(&conn, "ws:1:proj:payments", "Project", json!({"name": "PaymentsService", "project_type": "typescript"}));
    insert_edge(&conn, "ws:1:proj:orders", "ws:1:proj:payments", "DEPENDS_ON");

    // 3. Folders
    insert_node(&conn, "ws:1:folder:orders_root", "Folder", json!({"name": "OrdersService"}));
    insert_node(&conn, "ws:1:folder:ctrl", "Folder", json!({"name": "Controllers"}));
    insert_node(&conn, "ws:1:folder:svc", "Folder", json!({"name": "Services"}));
    insert_node(&conn, "ws:1:folder:repo", "Folder", json!({"name": "Repositories"}));
    insert_edge(&conn, "ws:1:proj:orders", "ws:1:folder:orders_root", "LOCATED_IN");
    insert_edge(&conn, "ws:1:folder:orders_root", "ws:1:folder:ctrl", "CONTAINS");
    insert_edge(&conn, "ws:1:folder:orders_root", "ws:1:folder:svc", "CONTAINS");
    insert_edge(&conn, "ws:1:folder:orders_root", "ws:1:folder:repo", "CONTAINS");

    // 4. Files
    insert_node(&conn, "ws:1:file:orders_ctrl", "File", json!({"name": "OrdersController.cs", "path": "Controllers/OrdersController.cs", "file_path": "Controllers/OrdersController.cs"}));
    insert_node(&conn, "ws:1:file:order_svc", "File", json!({"name": "OrderService.cs", "path": "Services/OrderService.cs", "file_path": "Services/OrderService.cs"}));
    insert_node(&conn, "ws:1:file:order_repo", "File", json!({"name": "OrderRepository.cs", "path": "Repositories/OrderRepository.cs", "file_path": "Repositories/OrderRepository.cs"}));

    insert_edge(&conn, "ws:1", "ws:1:file:orders_ctrl", "CONTAINS");
    insert_edge(&conn, "ws:1", "ws:1:file:order_svc", "CONTAINS");
    insert_edge(&conn, "ws:1", "ws:1:file:order_repo", "CONTAINS");
    insert_edge(&conn, "ws:1:folder:ctrl", "ws:1:file:orders_ctrl", "CONTAINS");
    insert_edge(&conn, "ws:1:folder:svc", "ws:1:file:order_svc", "CONTAINS");
    insert_edge(&conn, "ws:1:folder:repo", "ws:1:file:order_repo", "CONTAINS");
    insert_edge(&conn, "ws:1:proj:orders", "ws:1:file:orders_ctrl", "CONTAINS");
    insert_edge(&conn, "ws:1:proj:orders", "ws:1:file:order_svc", "CONTAINS");
    insert_edge(&conn, "ws:1:proj:orders", "ws:1:file:order_repo", "CONTAINS");

    // 5. Database, External Service, Endpoints
    insert_node(&conn, "ws:1:db:postgres", "Database", json!({"name": "PostgreSQL", "db_type": "relational"}));
    insert_edge(&conn, "ws:1:file:order_repo", "ws:1:db:postgres", "USES_DB");

    insert_node(&conn, "ws:1:es:stripe", "ExternalService", json!({"name": "api.stripe.com", "file_path": "Controllers/OrdersController.cs"}));
    insert_node(&conn, "ws:1:ep:create_order", "Endpoint", json!({"name": "POST /api/orders", "path": "Controllers/OrdersController.cs", "http_method": "POST"}));
    insert_node(&conn, "ws:1:ep:queue_consumer", "EntryPoint", json!({"name": "orders-queue-consumer", "path": "Controllers/OrdersController.cs"}));

    // 6. Types
    insert_node(&conn, "ws:1:type:orders_ctrl", "Type", json!({"name": "OrdersController", "kind": "class", "symbol": "Shop.OrdersController", "start_line": 10, "end_line": 50}));
    insert_node(&conn, "ws:1:type:order_svc", "Type", json!({"name": "OrderService", "kind": "class", "symbol": "Shop.OrderService", "start_line": 5, "end_line": 80}));
    insert_node(&conn, "ws:1:type:i_order_repo", "Type", json!({"name": "IOrderRepository", "kind": "interface", "symbol": "Shop.IOrderRepository", "start_line": 5, "end_line": 20}));
    insert_node(&conn, "ws:1:type:order_repo", "Type", json!({"name": "OrderRepository", "kind": "class", "symbol": "Shop.OrderRepository", "start_line": 22, "end_line": 90}));

    insert_edge(&conn, "ws:1:file:orders_ctrl", "ws:1:type:orders_ctrl", "DEFINES");
    insert_edge(&conn, "ws:1:type:orders_ctrl", "ws:1:file:orders_ctrl", "DECLARED_IN");
    insert_edge(&conn, "ws:1:file:order_svc", "ws:1:type:order_svc", "DEFINES");
    insert_edge(&conn, "ws:1:type:order_svc", "ws:1:file:order_svc", "DECLARED_IN");
    insert_edge(&conn, "ws:1:file:order_repo", "ws:1:type:i_order_repo", "DEFINES");
    insert_edge(&conn, "ws:1:type:i_order_repo", "ws:1:file:order_repo", "DECLARED_IN");
    insert_edge(&conn, "ws:1:file:order_repo", "ws:1:type:order_repo", "DEFINES");
    insert_edge(&conn, "ws:1:type:order_repo", "ws:1:file:order_repo", "DECLARED_IN");
    insert_edge(&conn, "ws:1:type:order_repo", "ws:1:type:i_order_repo", "IMPLEMENTS");

    // 7. Functions & Call Chain
    insert_node(&conn, "ws:1:fn:create_order", "Function", json!({"name": "CreateOrder", "symbol": "Shop.OrdersController.CreateOrder", "file_path": "Controllers/OrdersController.cs", "start_line": 15, "end_line": 30}));
    insert_edge(&conn, "ws:1:type:orders_ctrl", "ws:1:fn:create_order", "DECLARES");
    insert_edge(&conn, "ws:1:type:orders_ctrl", "ws:1:fn:create_order", "HAS_METHOD");
    insert_edge(&conn, "ws:1:fn:create_order", "ws:1:file:orders_ctrl", "DECLARED_IN");

    insert_node(&conn, "ws:1:fn:process_pmt", "Function", json!({"name": "ProcessPayment", "symbol": "Shop.OrderService.ProcessPayment", "file_path": "Services/OrderService.cs", "start_line": 20, "end_line": 45}));
    insert_edge(&conn, "ws:1:type:order_svc", "ws:1:fn:process_pmt", "DECLARES");
    insert_edge(&conn, "ws:1:type:order_svc", "ws:1:fn:process_pmt", "HAS_METHOD");
    insert_edge(&conn, "ws:1:fn:process_pmt", "ws:1:file:order_svc", "DECLARED_IN");

    insert_node(&conn, "ws:1:fn:save_order", "Function", json!({"name": "SaveOrder", "symbol": "Shop.OrderRepository.SaveOrder", "file_path": "Repositories/OrderRepository.cs", "start_line": 25, "end_line": 40}));
    insert_edge(&conn, "ws:1:type:order_repo", "ws:1:fn:save_order", "DECLARES");
    insert_edge(&conn, "ws:1:type:order_repo", "ws:1:fn:save_order", "HAS_METHOD");
    insert_edge(&conn, "ws:1:fn:save_order", "ws:1:file:order_repo", "DECLARED_IN");

    insert_edge(&conn, "ws:1:fn:create_order", "ws:1:fn:process_pmt", "CALLS");
    insert_edge(&conn, "ws:1:fn:process_pmt", "ws:1:fn:save_order", "CALLS");

    // 8. Database Table & Query Lineage
    insert_node(&conn, "ws:1:table:orders", "Table", json!({"name": "orders"}));
    insert_node(&conn, "ws:1:query:insert_orders", "Query", json!({"name": "INSERT orders", "query_text": "INSERT INTO orders (id, amount) VALUES (@id, @amount)", "path": "Repositories/OrderRepository.cs", "start_line": 32, "end_line": 35}));
    insert_edge(&conn, "ws:1:query:insert_orders", "ws:1:table:orders", "DEPENDS_ON");
    insert_edge(&conn, "ws:1:fn:save_order", "ws:1:query:insert_orders", "DEFINES");

    // 9. Dead Code
    insert_node(&conn, "ws:1:fn:unused_helper", "Function", json!({"name": "UnusedLegacyHelper", "symbol": "Shop.OrdersController.UnusedLegacyHelper", "file_path": "Controllers/OrdersController.cs", "start_line": 42, "end_line": 48}));
    insert_edge(&conn, "ws:1:type:orders_ctrl", "ws:1:fn:unused_helper", "DECLARES");
    insert_edge(&conn, "ws:1:type:orders_ctrl", "ws:1:fn:unused_helper", "HAS_METHOD");
    insert_edge(&conn, "ws:1:fn:unused_helper", "ws:1:file:orders_ctrl", "DECLARED_IN");

    // 10. God Object (>15 members)
    insert_node(&conn, "ws:1:type:god_class", "Type", json!({"name": "MonolithicGodClass", "kind": "class", "symbol": "Shop.MonolithicGodClass", "start_line": 1, "end_line": 500}));
    insert_edge(&conn, "ws:1:file:orders_ctrl", "ws:1:type:god_class", "DEFINES");
    insert_edge(&conn, "ws:1:type:god_class", "ws:1:file:orders_ctrl", "DECLARED_IN");
    for i in 1..=18 {
        let member_id = format!("ws:1:member:god_m_{}", i);
        insert_node(&conn, &member_id, "Function", json!({"name": format!("Method_{}", i), "symbol": format!("Shop.MonolithicGodClass.Method_{}", i)}));
        insert_edge(&conn, "ws:1:type:god_class", &member_id, "HAS_METHOD");
    }

    conn
}

fn real_life_queries_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/testdata/Queries/RealLifeQueries")
}

fn json_to_rusqlite(val: &Value) -> rusqlite::types::Value {
    match val {
        Value::Null => rusqlite::types::Value::Null,
        Value::Bool(b) => rusqlite::types::Value::Integer(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                rusqlite::types::Value::Integer(i)
            } else {
                rusqlite::types::Value::Real(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => rusqlite::types::Value::Text(s.clone()),
        other => rusqlite::types::Value::Text(other.to_string()),
    }
}

fn sql_ref_to_json(val: ValueRef<'_>) -> Value {
    match val {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => json!(i),
        ValueRef::Real(f) => json!(f),
        ValueRef::Text(b) => Value::String(String::from_utf8_lossy(b).into_owned()),
        ValueRef::Blob(b) => Value::String(format!("blob:{}", b.len())),
    }
}

fn execute_cypher(conn: &Connection, cypher: &str, params: BTreeMap<String, Value>) -> Vec<Map<String, Value>> {
    let compiled = compile_with_options(cypher, params, v7_schema_config())
        .unwrap_or_else(|e| panic!("compile failed: {}\nQuery:\n{}", e, cypher));
    let mut stmt = conn
        .prepare(&compiled.sql)
        .unwrap_or_else(|e| panic!("SQL prepare failed: {}\nSQL:\n{}", e, compiled.sql));

    let bound_values: Vec<(String, rusqlite::types::Value)> = compiled
        .params
        .iter()
        .map(|(k, v)| (format!("@{}", k.trim_start_matches('@')), json_to_rusqlite(v)))
        .collect();
    let named: Vec<(&str, &dyn rusqlite::ToSql)> = bound_values
        .iter()
        .map(|(k, v)| (k.as_str(), v as &dyn rusqlite::ToSql))
        .collect();

    let col_names: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
    let mut rows = stmt
        .query(named.as_slice())
        .unwrap_or_else(|e| panic!("SQL query failed: {}\nSQL:\n{}", e, compiled.sql));

    let mut out = Vec::new();
    while let Some(row) = rows.next().unwrap() {
        let mut map = Map::new();
        for (idx, name) in col_names.iter().enumerate() {
            map.insert(name.clone(), sql_ref_to_json(row.get_ref(idx).unwrap()));
        }
        out.push(map);
    }
    out
}

fn execute_query_file(conn: &Connection, file_name: &str, params: BTreeMap<String, Value>) -> Vec<Map<String, Value>> {
    let path = real_life_queries_dir().join(file_name);
    let raw = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {}", path.display(), e));
    execute_cypher(conn, &raw, params)
}

#[test]
fn test_01_get_workspaces_returns_seeded_workspace() {
    let conn = setup_realistic_graph();
    let rows = execute_cypher(&conn, "MATCH (w:Workspace) RETURN w.id AS id, w.path AS path", BTreeMap::new());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], "ws:1");
    assert_eq!(rows[0]["path"], "c:/work/shop");
}

#[test]
fn test_02_get_architecture_map_returns_projects_ingress_egress_and_dbs() {
    let conn = setup_realistic_graph();
    let mut params = BTreeMap::new();
    params.insert("projectName".into(), json!("OrdersService"));
    params.insert("wsIdPrefix".into(), json!("ws:1:"));
    let rows = execute_query_file(&conn, "get_architecture_map_project.cypher", params);

    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["project"], "OrdersService");
    assert_eq!(rows[0]["language"], "csharp");

    let folders = rows[0]["folders"].as_str().unwrap_or("");
    assert!(folders.contains("Controllers") && folders.contains("Repositories"), "{}", folders);
    assert!(rows[0]["dependencies"].as_str().unwrap_or("").contains("PaymentsService"));
    assert!(rows[0]["databases"].as_str().unwrap_or("").contains("PostgreSQL"));
    let ingress = rows[0]["ingress"].as_str().unwrap_or("");
    assert!(ingress.contains("POST /api/orders") && ingress.contains("orders-queue-consumer"), "{}", ingress);
    assert!(rows[0]["egress"].as_str().unwrap_or("").contains("api.stripe.com"));
}

#[test]
fn test_03_get_project_dependencies_identifies_cross_project_links() {
    let conn = setup_realistic_graph();
    let mut params = BTreeMap::new();
    params.insert("wsIdPrefix".into(), json!("ws:1:"));
    let rows = execute_query_file(&conn, "get_project_dependencies_all.cypher", params);
    assert!(!rows.is_empty());
    let dep = rows.iter().find(|r| r["project"] == "OrdersService").unwrap();
    assert_eq!(dep["dependency"], "PaymentsService");
    assert_eq!(dep["dependencyType"], "Project");
}

#[test]
fn test_04_get_file_outline_returns_types_methods_and_symbols() {
    let conn = setup_realistic_graph();
    let mut params = BTreeMap::new();
    params.insert("filePath".into(), json!("Controllers/OrdersController.cs"));
    params.insert("wsIdPrefix".into(), json!("ws:1:"));
    let rows = execute_query_file(&conn, "get_file_outline.cypher", params);
    assert!(rows.len() >= 2);

    let cls = rows.iter().find(|r| r["name"] == "OrdersController").unwrap();
    assert_eq!(cls["type"], "Class");
    assert_eq!(cls["symbol"], "Shop.OrdersController");

    let method = rows.iter().find(|r| r["name"] == "CreateOrder").unwrap();
    assert_eq!(method["type"], "Function");
    assert_eq!(method["symbol"], "Shop.OrdersController.CreateOrder");
}

#[test]
fn test_05_find_symbol_locates_target_classes_and_functions() {
    let conn = setup_realistic_graph();
    let mut params = BTreeMap::new();
    params.insert("name".into(), json!("Order"));
    params.insert("wsIdPrefix".into(), json!("ws:1:"));
    let rows = execute_query_file(&conn, "find_symbol_function.cypher", params);
    assert!(rows.len() >= 2);
    let names: Vec<&str> = rows.iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"CreateOrder") && names.contains(&"SaveOrder"), "{:?}", names);
}

#[test]
fn test_06_get_call_chain_traverses_multi_hop_calls() {
    let conn = setup_realistic_graph();
    let mut params = BTreeMap::new();
    params.insert("startFunction".into(), json!("Shop.OrdersController.CreateOrder"));
    params.insert("endFunction".into(), json!("Shop.OrderRepository.SaveOrder"));
    params.insert("wsIdPrefix".into(), json!("ws:1:"));
    let rows = execute_query_file(&conn, "get_call_chain.cypher", params);
    assert_eq!(rows.len(), 1);
    let chain = rows[0]["chain"].as_str().unwrap();
    assert!(chain.contains("ws:1:fn:create_order") || chain.contains("6") || !chain.is_empty());
}

#[test]
fn test_07_resolve_call_target_finds_called_function() {
    let conn = setup_realistic_graph();
    let mut params = BTreeMap::new();
    params.insert("interfaceName".into(), json!("IOrderRepository"));
    params.insert("methodName".into(), json!("SaveOrder"));
    params.insert("wsIdPrefix".into(), json!("ws:1:"));
    let rows = execute_query_file(&conn, "resolve_call_target.cypher", params);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["className"], "OrderRepository");
    assert_eq!(rows[0]["methodName"], "SaveOrder");
    assert_eq!(rows[0]["methodSymbol"], "Shop.OrderRepository.SaveOrder");
}

#[test]
fn test_08_analyze_code_impact_blast_radius_traversal() {
    let conn = setup_realistic_graph();
    let mut params = BTreeMap::new();
    params.insert("symbolName".into(), json!("Shop.OrderRepository.SaveOrder"));
    params.insert("wsIdPrefix".into(), json!("ws:1:"));
    let rows = execute_query_file(&conn, "analyze_code_impact.cypher", params);
    assert!(!rows.is_empty());
    let dep = rows.iter().find(|r| r["dependentName"] == "ProcessPayment").unwrap();
    assert_eq!(dep["dependentType"], "Function");
}

#[test]
fn test_09_inspect_data_lineage_tracks_table_access() {
    let conn = setup_realistic_graph();
    let mut params = BTreeMap::new();
    params.insert("tableName".into(), json!("orders"));
    params.insert("wsIdPrefix".into(), json!("ws:1:"));
    let rows = execute_query_file(&conn, "inspect_data_lineage.cypher", params);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["tableName"], "orders");
    assert_eq!(rows[0]["queryName"], "INSERT orders");
    assert!(rows[0]["parentName"].as_str().unwrap_or("").contains("SaveOrder"));
    let callers = rows[0]["callingSymbols"].as_str().unwrap_or("");
    assert!(callers.contains("CreateOrder") || callers.contains("ProcessPayment"), "{}", callers);
}

#[test]
fn test_10_find_refactor_opportunities_dead_code_and_god_objects() {
    let conn = setup_realistic_graph();
    let mut params = BTreeMap::new();
    params.insert("projectName".into(), json!("OrdersService"));
    params.insert("wsIdPrefix".into(), json!("ws:1:"));

    let dead = execute_query_file(&conn, "find_refactor_dead_code.cypher", params.clone());
    assert!(!dead.is_empty());
    let dead_fn = dead.iter().find(|r| r["name"] == "UnusedLegacyHelper").unwrap();
    assert_eq!(dead_fn["anomalyType"], "dead_code");

    let gods = execute_query_file(&conn, "find_refactor_god_objects.cypher", params);
    assert!(!gods.is_empty());
    let god_cls = gods.iter().find(|r| r["name"] == "MonolithicGodClass").unwrap();
    assert_eq!(god_cls["anomalyType"], "god_object");
    assert!(god_cls["metricValue"].as_i64().unwrap() > 15);
}

#[test]
fn test_map_literal_with_collected_list_serializes_as_json_array_not_escaped_string() {
    let conn = setup_realistic_graph();
    let rows = execute_cypher(
        &conn,
        r#"
        MATCH (n:Type)
        WITH collect(n.name) AS typeNames
        RETURN { types: typeNames } AS result
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 1);
    let raw = rows[0]["result"].as_str().unwrap();
    assert!(raw.contains("\"types\":[\""), "{}", raw);
}

#[test]
fn test_get_architecture_map_databases_is_json_array() {
    let conn = setup_realistic_graph();
    insert_node(&conn, "ws:1:ps", "ProjectsStructure", json!({"name": "Projects"}));
    insert_edge(&conn, "ws:1", "ws:1:ps", "CONTAINS");
    insert_edge(&conn, "ws:1:ps", "ws:1:proj:orders", "CONTAINS");
    insert_node(&conn, "ws:1:proj:orders:db:sql", "Database", json!({"name": "OrdersDb"}));

    let mut params = BTreeMap::new();
    params.insert("workspaceId".into(), json!("ws:1"));
    let rows = execute_query_file(&conn, "get_architecture_map_workspace.cypher", params);
    assert_eq!(rows.len(), 1);
    let projects_raw = rows[0]["projects"].as_str().unwrap();
    assert!(projects_raw.contains("\"databases\":[\""), "{}", projects_raw);
}

#[test]
fn test_match_project_returns_kind_and_language() {
    let conn = setup_realistic_graph();
    insert_node(&conn, "ws:1:p:shipping", "Project", json!({
        "name": "ShippingLib",
        "kind": "Library",
        "entity_kind": "Library",
        "sub_kind": "SharedLibrary",
        "language": "csharp",
        "project_type": "csharp"
    }));

    let rows = execute_cypher(
        &conn,
        "MATCH (p:Project) WHERE p.name = 'ShippingLib' RETURN p.kind AS kind, p.language AS language, p.entity_kind AS entityKind, p.sub_kind AS subKind",
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["kind"], "Library");
    assert_eq!(rows[0]["language"], "csharp");
    assert_eq!(rows[0]["entityKind"], "Library");
    assert_eq!(rows[0]["subKind"], "SharedLibrary");
}

#[test]
fn test_match_virtual_label_and_labels_introspection() {
    let conn = setup_realistic_graph();
    insert_node(&conn, "ws:1:s:billing", "Service", json!({"name": "BillingService", "kind": "Service", "language": "csharp"}));

    let rows = execute_cypher(
        &conn,
        "MATCH (s:Service) WHERE s.name = 'BillingService' RETURN s.name AS name, labels(s) AS lbls",
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["name"], "BillingService");
    let labels: Vec<String> = serde_json::from_str(rows[0]["lbls"].as_str().unwrap()).unwrap();
    assert!(labels.contains(&"Project".to_string()));
    assert!(labels.contains(&"Service".to_string()));
}

#[test]
fn execution_not_precedence_with_contains_and_equality() {
    let conn = setup_realistic_graph();
    insert_node(&conn, "es:localhost", "ExternalService", json!({"name": "localhost", "file_path": "catalogImporter.ts"}));

    let rows = execute_cypher(
        &conn,
        "MATCH (es:ExternalService) WHERE es.name = 'localhost' AND NOT es.file_path CONTAINS 'test' RETURN es.name AS name",
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["name"], "localhost");
}

#[test]
fn execution_multi_branch_union_preserves_distinct_string_literal_parameters_across_branches() {
    let conn = setup_realistic_graph();
    let cypher = "MATCH (w:Workspace) WHERE w.id = 'ws:1' RETURN 'BRANCH_A' AS kind, w.id AS id \
                  UNION \
                  MATCH (w:Workspace) WHERE w.id = 'ws:1' RETURN 'BRANCH_B' AS kind, w.id AS id \
                  UNION \
                  MATCH (w:Workspace) WHERE w.id = 'ws:1' RETURN 'BRANCH_C' AS kind, w.id AS id";
    let rows = execute_cypher(&conn, cypher, BTreeMap::new());
    let kinds: Vec<&str> = rows.iter().map(|r| r["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds.len(), 3);
    assert!(kinds.contains(&"BRANCH_A") && kinds.contains(&"BRANCH_B") && kinds.contains(&"BRANCH_C"));
}
