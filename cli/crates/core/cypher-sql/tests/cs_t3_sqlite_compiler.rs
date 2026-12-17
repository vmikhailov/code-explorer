#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::borrow::Cow;
use std::collections::BTreeMap;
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

    conn.create_scalar_function("power", 2, det, |ctx| {
        let x: f64 = ctx.get(0)?;
        let y: f64 = ctx.get(1)?;
        Ok(x.powf(y))
    })
    .unwrap();

    conn.create_scalar_function("sqrt", 1, det, |ctx| {
        let x: f64 = ctx.get(0)?;
        Ok(x.sqrt())
    })
    .unwrap();

    conn.create_scalar_function("properties", 1, det, |ctx| {
        let s: Option<String> = ctx.get(0)?;
        Ok(s.unwrap_or_else(|| "{}".to_string()))
    })
    .unwrap();

    conn.create_scalar_function("keys", 1, det, |ctx| {
        let s: Option<String> = ctx.get(0)?;
        let Some(s) = s else {
            return Ok("[]".to_string());
        };
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&s) {
            let keys: Vec<&str> = map.keys().map(String::as_str).collect();
            return Ok(serde_json::to_string(&keys).unwrap_or_else(|_| "[]".to_string()));
        }
        Ok("[]".to_string())
    })
    .unwrap();
}

fn setup_base_db() -> Connection {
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
    conn
}

fn setup_seeded_db() -> Connection {
    let conn = setup_base_db();
    insert_node(&conn, "ws:1", "Workspace", json!({"name": "MyProject", "path": "c:/projects/my_project"}));
    insert_node(&conn, "file:1", "File", json!({"name": "Order.cs", "path": "src/Order.cs", "file_path": "src/Order.cs"}));
    insert_node(&conn, "file:2", "File", json!({"name": "Customer.cs", "path": "src/Customer.cs", "file_path": "src/Customer.cs"}));
    insert_node(&conn, "type:order", "Type", json!({"name": "OrderService", "kind": "class", "symbol": "MyProject.OrderService"}));
    insert_node(&conn, "type:customer", "Type", json!({"name": "ICustomer", "kind": "interface", "symbol": "MyProject.ICustomer"}));
    insert_node(&conn, "fn:process", "Function", json!({"name": "ProcessOrder", "symbol": "MyProject.OrderService.ProcessOrder", "start_line": 10, "end_line": 25}));
    insert_node(&conn, "fn:save", "Function", json!({"name": "SaveToDb", "symbol": "MyProject.OrderService.SaveToDb", "start_line": 30, "end_line": 45}));
    insert_node(&conn, "fn:notify", "Function", json!({"name": "SendNotification", "symbol": "MyProject.OrderService.SendNotification", "start_line": 50, "end_line": 65}));

    insert_edge(&conn, "ws:1", "file:1", "CONTAINS", None);
    insert_edge(&conn, "ws:1", "file:2", "CONTAINS", None);
    insert_edge(&conn, "file:1", "type:order", "DEFINES", None);
    insert_edge(&conn, "file:2", "type:customer", "DEFINES", None);
    insert_edge(&conn, "type:order", "fn:process", "HAS_METHOD", None);
    insert_edge(&conn, "type:order", "fn:save", "HAS_METHOD", None);
    insert_edge(&conn, "type:order", "fn:notify", "HAS_METHOD", None);
    insert_edge(&conn, "fn:process", "fn:save", "CALLS", None);
    insert_edge(&conn, "fn:save", "fn:notify", "CALLS", None);
    conn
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

fn insert_edge(conn: &Connection, from_id: &str, to_id: &str, kind: &str, props: Option<Value>) {
    let kind_id = rel_kind_id(kind).unwrap_or_else(|| panic!("unknown rel kind {}", kind));
    let props_str = props.unwrap_or_else(|| json!({})).to_string();
    conn.execute(
        "INSERT INTO edges (from_id, to_id, kind, properties) VALUES ((SELECT nid FROM nodes WHERE id = ?1), (SELECT nid FROM nodes WHERE id = ?2), ?3, jsonb(?4))",
        rusqlite::params![from_id, to_id, kind_id, props_str],
    )
    .unwrap();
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

fn execute_cypher_with_cfg(
    conn: &Connection,
    cypher: &str,
    params: BTreeMap<String, Value>,
    cfg: SchemaConfig,
) -> Vec<Map<String, Value>> {
    let compiled = compile_with_options(cypher, params, cfg)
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

fn execute_cypher(
    conn: &Connection,
    cypher: &str,
    params: BTreeMap<String, Value>,
) -> Vec<Map<String, Value>> {
    execute_cypher_with_cfg(conn, cypher, params, v7_schema_config())
}

fn explain_plan(conn: &Connection, sql: &str) -> String {
    let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {}", sql)).unwrap();
    let mut rows = stmt.query([]).unwrap();
    let mut details = Vec::new();
    while let Some(row) = rows.next().unwrap() {
        let d: String = row.get(3).unwrap();
        details.push(d);
    }
    details.join(" | ")
}

// --- SqliteCompilerTests.cs (39 tests) ---

#[test]
fn test_simple_node_filter_returns_matching_node() {
    let conn = setup_seeded_db();
    let mut params = BTreeMap::new();
    params.insert("name".into(), json!("OrderService"));
    let rows = execute_cypher(
        &conn,
        "MATCH (n:Type) WHERE n.name = $name RETURN n.name AS name, n.symbol AS fullName",
        params,
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["name"], "OrderService");
    assert_eq!(rows[0]["fullName"], "MyProject.OrderService");
}

#[test]
fn test_multi_hop_pattern_navigates_graph() {
    let conn = setup_seeded_db();
    let rows = execute_cypher(
        &conn,
        r#"
        MATCH (w:Workspace)-[:CONTAINS]->(f:File)-[:DEFINES]->(c:Type)
        RETURN w.name AS wsName, f.name AS fileName, c.name AS className
        ORDER BY className ASC
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["className"], "ICustomer");
    assert_eq!(rows[1]["className"], "OrderService");
    assert_eq!(rows[1]["fileName"], "Order.cs");
}

#[test]
fn test_case_expression_and_labels_access() {
    let conn = setup_seeded_db();
    let rows = execute_cypher(
        &conn,
        r#"
        MATCH (n) WHERE n:Type OR n:Function
        RETURN n.name AS name,
               CASE WHEN n:Type THEN (CASE WHEN n.kind = 'class' THEN 'Class' ELSE 'Interface' END)
                    ELSE labels(n)[0] END AS mappedType
        ORDER BY name ASC
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 5);
    let order_row = rows.iter().find(|r| r["name"] == "OrderService").unwrap();
    assert_eq!(order_row["mappedType"], "Class");
    let fn_row = rows.iter().find(|r| r["name"] == "ProcessOrder").unwrap();
    assert_eq!(fn_row["mappedType"], "Function");
}

#[test]
fn test_optional_match_preserves_rows_when_no_match() {
    let conn = setup_seeded_db();
    let rows = execute_cypher(
        &conn,
        r#"
        MATCH (f:File)
        OPTIONAL MATCH (f)-[:DEFINES]->(c:Type {kind: 'class'})
        RETURN f.name AS fileName, c.name AS className
        ORDER BY fileName ASC
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 2);
    let cust = rows.iter().find(|r| r["fileName"] == "Customer.cs").unwrap();
    assert!(cust["className"].is_null());
    let order = rows.iter().find(|r| r["fileName"] == "Order.cs").unwrap();
    assert_eq!(order["className"], "OrderService");
}

#[test]
fn test_recursive_cte_variable_length_call_chain() {
    let conn = setup_seeded_db();
    let rows = execute_cypher(
        &conn,
        r#"
        MATCH path = (src:Function {name: 'ProcessOrder'})-[:CALLS*1..5]->(tgt:Function)
        RETURN src.name AS srcName, tgt.name AS tgtName, nodes(path) AS chain
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 2);
    let targets: Vec<&str> = rows.iter().map(|r| r["tgtName"].as_str().unwrap()).collect();
    assert!(targets.contains(&"SaveToDb"));
    assert!(targets.contains(&"SendNotification"));
}

#[test]
fn test_aggregations_count_and_collect() {
    let conn = setup_seeded_db();
    let rows = execute_cypher(
        &conn,
        r#"
        MATCH (c:Type)-[:HAS_METHOD]->(m:Function)
        RETURN c.name AS className, count(m) AS methodCount
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["className"], "OrderService");
    assert_eq!(rows[0]["methodCount"].as_i64(), Some(3));
}

#[test]
fn test_optional_match_single_node_with_where_predicate_preserves_condition_in_on_clause() {
    let conn = setup_seeded_db();
    insert_node(&conn, "ep:1", "Endpoint", json!({"name": "OrderEndpoint", "path": "src/Order.cs"}));
    insert_node(&conn, "ep:2", "Endpoint", json!({"name": "OtherEndpoint", "path": "src/Other.cs"}));

    let cypher = r#"
        MATCH (f:File)
        OPTIONAL MATCH (ep:Endpoint) WHERE ep.path = f.path
        RETURN f.name AS fileName, ep.name AS endpointName
        ORDER BY fileName ASC
    "#;
    let compiled = compile_with_options(cypher, BTreeMap::new(), v7_schema_config()).unwrap();
    assert!(
        compiled.sql.contains("LEFT JOIN nodes ep ON")
            && compiled.sql.contains("ep.kind = 11")
            && compiled.sql.contains("(ep.path = f.path)"),
        "{}",
        compiled.sql
    );

    let rows = execute_cypher(&conn, cypher, BTreeMap::new());
    assert_eq!(rows.len(), 2);
    let cust = rows.iter().find(|r| r["fileName"] == "Customer.cs").unwrap();
    assert!(cust["endpointName"].is_null());
    let order = rows.iter().find(|r| r["fileName"] == "Order.cs").unwrap();
    assert_eq!(order["endpointName"], "OrderEndpoint");
}

#[test]
fn test_optional_match_single_node_with_in_list_comprehension_does_not_cartesian_join() {
    let conn = setup_seeded_db();
    insert_node(&conn, "es:1", "ExternalService", json!({"name": "PaymentApi", "file_path": "src/Order.cs"}));
    insert_node(&conn, "es:2", "ExternalService", json!({"name": "BillingApi", "file_path": "src/External.cs"}));

    let cypher = r#"
        MATCH (w:Workspace)-[:CONTAINS]->(f:File)
        WITH w, collect(DISTINCT f) AS files
        WITH w, files, [x IN files | x.path] AS filePaths
        OPTIONAL MATCH (es:ExternalService) WHERE es.file_path IN filePaths
        RETURN w.name AS wsName, collect(DISTINCT es.name) AS egress
    "#;
    let compiled = compile_with_options(cypher, BTreeMap::new(), v7_schema_config()).unwrap();
    assert!(
        compiled.sql.contains("LEFT JOIN nodes es ON")
            && compiled.sql.contains("es.kind = 9")
            && compiled.sql.contains("es.file_path = f.path"),
        "expected list comprehension collapsed to equality join in ON clause:\n{}",
        compiled.sql
    );

    let rows = execute_cypher(&conn, cypher, BTreeMap::new());
    assert_eq!(rows.len(), 1);
    let egress = rows[0]["egress"].as_str().unwrap();
    assert!(egress.contains("PaymentApi"), "{}", egress);
    assert!(!egress.contains("BillingApi"), "{}", egress);
}

#[test]
fn test_attributed_to_compilation() {
    let cypher = r#"
        MATCH path = (ep:EntryPoint)<-[:IMPLEMENTS]-(fn:Function)-[:CALLS*0..15]->(sink)
        WHERE ep.id STARTS WITH '1:' AND (sink:ExternalService OR sink:DB OR sink:Query)
        RETURN ep.id AS from_id, sink.id AS to_id, min(length(path)) AS hops, labels(sink)[0] AS sinkKind
    "#;
    let compiled = compile_with_options(cypher, BTreeMap::new(), v7_schema_config()).unwrap();
    assert!(!compiled.sql.is_empty());
}

#[test]
fn test_length_on_variable_length_relationship() {
    let conn = setup_seeded_db();
    let rows = execute_cypher(
        &conn,
        r#"
        MATCH (a:Function)-[r:CALLS*1..2]->(b:Function)
        WHERE a.id = 'fn:process'
        RETURN b.id AS to_id, length(r) AS hops, size(r) AS relSize
        ORDER BY hops
        "#,
        BTreeMap::new(),
    );
    assert!(!rows.is_empty());
    assert_eq!(rows[0]["hops"].as_i64(), Some(1));
    assert_eq!(rows[0]["relSize"].as_i64(), Some(1));
}

#[test]
fn test_relationship_functions_type_start_node_end_node_properties() {
    let conn = setup_seeded_db();
    let rows = execute_cypher(
        &conn,
        r#"
        MATCH (a:Function)-[r:CALLS]->(b:Function)
        RETURN type(r) AS relType, startNode(r) AS fromId, endNode(r) AS toId, properties(r) AS relProps, r.kind AS rKind
        LIMIT 1
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["relType"], "CALLS");
    assert_eq!(rows[0]["rKind"], "CALLS");
    assert_eq!(rows[0]["fromId"], "fn:process");
    assert_eq!(rows[0]["toId"], "fn:save");
}

#[test]
fn test_return_relationship_object() {
    let conn = setup_seeded_db();
    let rows = execute_cypher(
        &conn,
        r#"
        MATCH (a:Function)-[r:CALLS]->(b:Function)
        RETURN r
        LIMIT 1
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 1);
    let rel_json = rows[0]["r"].as_str().unwrap();
    assert!(rel_json.contains("\"type\":\"CALLS\""), "{}", rel_json);
    assert!(rel_json.contains("\"from\":\"fn:process\""), "{}", rel_json);
    assert!(rel_json.contains("\"to\":\"fn:save\""), "{}", rel_json);
}

#[test]
fn test_with_distinct_propagates_to_select() {
    let cypher = r#"
        MATCH (n)-[r]->(m)
        WITH DISTINCT labels(n)[0] AS fromLabel, type(r) AS relType, labels(m)[0] AS toLabel
        RETURN fromLabel, relType, toLabel
    "#;
    let compiled = compile_with_options(cypher, BTreeMap::new(), v7_schema_config()).unwrap();
    assert!(compiled.sql.starts_with("SELECT DISTINCT"), "{}", compiled.sql);
}

#[test]
fn test_pattern_expression_with_outer_target_node() {
    let conn = setup_seeded_db();
    insert_node(&conn, "proj:1", "Project", json!({"name": "MyProject"}));
    insert_node(&conn, "pkg:1", "Package", json!({"name": "MyPkg"}));
    insert_node(&conn, "pkg:2", "Package", json!({"name": "OtherPkg"}));
    insert_edge(&conn, "proj:1", "pkg:1", "DEPENDS_ON", None);
    insert_edge(&conn, "proj:1", "pkg:2", "DEPENDS_ON", None);
    insert_edge(&conn, "pkg:1", "proj:1", "IMPLEMENTED_BY", None);

    let rows = execute_cypher(
        &conn,
        r#"
        MATCH (p:Project {id: 'proj:1'})-[:DEPENDS_ON]->(pkg:Package)
        WHERE NOT (pkg)-[:IMPLEMENTED_BY]->(p)
        RETURN pkg.id AS id
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], "pkg:2");
}

#[test]
fn test_semantic_role_labels_service_app_library_matching() {
    let conn = setup_seeded_db();
    insert_node(&conn, "proj:svc", "Service", json!({"name": "OrdersApi", "role": "Service"}));
    insert_node(&conn, "proj:app", "App", json!({"name": "ShopWeb", "role": "FrontendApp"}));
    insert_node(&conn, "proj:lib", "Library", json!({"name": "ShopCore", "role": "SharedLibrary", "is_library": true}));
    insert_node(&conn, "proj:worker", "Worker", json!({"name": "NotificationWorker", "role": "Worker"}));
    insert_node(&conn, "proj:cli", "CliTool", json!({"name": "MigratorCli", "role": "CliTool"}));
    insert_node(&conn, "proj:generic", "Project", json!({"name": "GeneralProj", "role": "Project"}));

    assert_eq!(execute_cypher(&conn, "MATCH (s:Service) RETURN s.name AS name", BTreeMap::new())[0]["name"], "OrdersApi");
    assert_eq!(execute_cypher(&conn, "MATCH (a:App) RETURN a.name AS name", BTreeMap::new())[0]["name"], "ShopWeb");
    assert_eq!(execute_cypher(&conn, "MATCH (l:Library) RETURN l.name AS name", BTreeMap::new())[0]["name"], "ShopCore");
    assert_eq!(execute_cypher(&conn, "MATCH (w:Worker) RETURN w.name AS name", BTreeMap::new())[0]["name"], "NotificationWorker");
    assert_eq!(execute_cypher(&conn, "MATCH (c:CliTool) RETURN c.name AS name", BTreeMap::new())[0]["name"], "MigratorCli");
    assert_eq!(execute_cypher(&conn, "MATCH (p:Project) RETURN p.name AS name", BTreeMap::new())[0]["name"], "GeneralProj");
    assert_eq!(execute_cypher(&conn, "MATCH (s) WHERE s:Service RETURN s.name AS name", BTreeMap::new())[0]["name"], "OrdersApi");

    let lbl_rows = execute_cypher(&conn, "MATCH (s:Service) RETURN labels(s) AS lbls", BTreeMap::new());
    let lbls = lbl_rows[0]["lbls"].as_str().unwrap();
    assert!(lbls.contains("Project") && lbls.contains("Service"), "{}", lbls);
}

#[test]
fn test_first_class_semantic_node_types_polymorphism() {
    let conn = setup_seeded_db();
    insert_node(&conn, "sem:svc", "Service", json!({"name": "BillingService", "role": "Service"}));
    insert_node(&conn, "sem:app", "App", json!({"name": "PortalApp", "role": "FrontendApp"}));
    insert_node(&conn, "sem:lib", "Library", json!({"name": "DomainCommon", "role": "SharedLibrary", "is_library": true}));
    insert_node(&conn, "sem:worker", "Worker", json!({"name": "AuditWorker", "role": "Worker"}));
    insert_node(&conn, "sem:cli", "CliTool", json!({"name": "AdminCli", "role": "CliTool"}));
    insert_node(&conn, "sem:proj", "Project", json!({"name": "LegacyProject", "role": "Service"}));

    assert_eq!(execute_cypher(&conn, "MATCH (s:Service) WHERE s.name = 'BillingService' RETURN s.name AS name", BTreeMap::new())[0]["name"], "BillingService");
    assert_eq!(execute_cypher(&conn, "MATCH (a:App) WHERE a.name = 'PortalApp' RETURN a.name AS name", BTreeMap::new())[0]["name"], "PortalApp");
    assert_eq!(execute_cypher(&conn, "MATCH (l:Library) WHERE l.name = 'DomainCommon' RETURN l.name AS name", BTreeMap::new())[0]["name"], "DomainCommon");
    assert_eq!(execute_cypher(&conn, "MATCH (w:Worker) WHERE w.name = 'AuditWorker' RETURN w.name AS name", BTreeMap::new())[0]["name"], "AuditWorker");
    assert_eq!(execute_cypher(&conn, "MATCH (c:CliTool) WHERE c.name = 'AdminCli' RETURN c.name AS name", BTreeMap::new())[0]["name"], "AdminCli");
    assert_eq!(execute_cypher(&conn, "MATCH (p:Project) RETURN p.name AS name", BTreeMap::new())[0]["name"], "LegacyProject");

    let lbls = execute_cypher(&conn, "MATCH (s:Service) WHERE s.name = 'BillingService' RETURN labels(s) AS lbls", BTreeMap::new())[0]["lbls"].as_str().unwrap().to_string();
    assert!(lbls.contains("Project") && lbls.contains("Service"), "{}", lbls);

    let lib_lbls = execute_cypher(&conn, "MATCH (l:Library) WHERE l.name = 'DomainCommon' RETURN labels(l) AS lbls", BTreeMap::new())[0]["lbls"].as_str().unwrap().to_string();
    assert!(lib_lbls.contains("Project") && lib_lbls.contains("Library"), "{}", lib_lbls);
}

#[test]
fn test_epic3_path_predicates_and_quantifiers() {
    let conn = setup_seeded_db();
    let rows = execute_cypher(&conn, "MATCH (a:Function) WHERE EXISTS((a)-[:CALLS]->(:Function)) RETURN a.name AS name", BTreeMap::new());
    assert!(!rows.is_empty());

    let rows2 = execute_cypher(&conn, "MATCH (a:Function) WHERE (a)-[:CALLS]->(:Function) RETURN a.name AS name", BTreeMap::new());
    assert_eq!(rows2.len(), rows.len());

    insert_node(&conn, "fn:tagged", "Function", json!({"name": "TaggedFn", "tags": ["security", "audit"]}));
    let rows_any = execute_cypher(&conn, "MATCH (f:Function) WHERE any(t IN f.tags WHERE t = 'security') RETURN f.name AS name", BTreeMap::new());
    assert_eq!(rows_any.len(), 1);
    assert_eq!(rows_any[0]["name"], "TaggedFn");

    let rows_all = execute_cypher(&conn, "MATCH (f:Function) WHERE all(t IN ['a', 'b'] WHERE t IN ['a', 'b', 'c']) RETURN f.name AS name LIMIT 1", BTreeMap::new());
    assert_eq!(rows_all.len(), 1);

    let rows_none = execute_cypher(&conn, "MATCH (f:Function) WHERE none(t IN f.tags WHERE t = 'nonexistent') AND f.name = 'TaggedFn' RETURN f.name AS name", BTreeMap::new());
    assert_eq!(rows_none.len(), 1);

    let rows_single = execute_cypher(&conn, "MATCH (f:Function) WHERE single(t IN f.tags WHERE t = 'security') AND f.name = 'TaggedFn' RETURN f.name AS name", BTreeMap::new());
    assert_eq!(rows_single.len(), 1);
}

#[test]
fn test_epic3_relationship_functions_in_with_and_aggregations() {
    let conn = setup_seeded_db();
    insert_edge(&conn, "fn:process", "fn:notify", "TRIGGERS", Some(json!({"via": "rabbitmq", "call_chain": "process->notify"})));

    let rows_direct = execute_cypher(
        &conn,
        "MATCH (a:Function)-[r:TRIGGERS]->(b:Function) RETURN r.via AS via, r.call_chain AS chain",
        BTreeMap::new(),
    );
    assert_eq!(rows_direct.len(), 1);
    assert_eq!(rows_direct[0]["via"], "rabbitmq");
    assert_eq!(rows_direct[0]["chain"], "process->notify");

    let rows_with = execute_cypher(
        &conn,
        r#"
        MATCH (a:Function)-[r]->(b:Function)
        WITH type(r) AS relType, startNode(r) AS src, endNode(r) AS dst, properties(r) AS props, count(r) AS cnt
        RETURN relType, src, dst, cnt
        ORDER BY relType
        "#,
        BTreeMap::new(),
    );
    assert!(!rows_with.is_empty());

    let rows_with_rel = execute_cypher(
        &conn,
        r#"
        MATCH (a:Function)-[r:TRIGGERS]->(b:Function)
        WITH r, count(b) AS cnt
        RETURN type(r) AS t, r.via AS via, cnt
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows_with_rel.len(), 1);
    assert_eq!(rows_with_rel[0]["t"], "TRIGGERS");
    assert_eq!(rows_with_rel[0]["via"], "rabbitmq");
}

#[test]
fn test_epic3_cartesian_product_decomposition() {
    let conn = setup_seeded_db();
    insert_node(&conn, "proj:decomp", "Project", json!({"name": "DecompApi"}));
    insert_node(&conn, "ep:d1", "Endpoint", json!({"name": "get_orders"}));
    insert_node(&conn, "ep:d2", "Endpoint", json!({"name": "create_order"}));
    insert_node(&conn, "db:d1", "Database", json!({"name": "orders_db"}));
    insert_node(&conn, "db:d2", "Database", json!({"name": "cache_redis"}));
    insert_edge(&conn, "proj:decomp", "ep:d1", "CONTAINS", None);
    insert_edge(&conn, "proj:decomp", "ep:d2", "CONTAINS", None);
    insert_edge(&conn, "proj:decomp", "db:d1", "USES_DB", None);
    insert_edge(&conn, "proj:decomp", "db:d2", "USES_DB", None);

    let rows = execute_cypher(
        &conn,
        r#"
        MATCH (p:Project) WHERE p.name = 'DecompApi'
        OPTIONAL MATCH (p)-[:CONTAINS]->(ep:Endpoint)
        OPTIONAL MATCH (p)-[:USES_DB]->(db:Database)
        RETURN p.name, collect(ep.name) AS eps, collect(db.name) AS dbs, count(ep) AS epCount, count(db) AS dbCount
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["eps"], "[\"get_orders\",\"create_order\"]");
    assert_eq!(rows[0]["dbs"], "[\"orders_db\",\"cache_redis\"]");
    assert_eq!(rows[0]["epCount"].as_i64(), Some(2));
    assert_eq!(rows[0]["dbCount"].as_i64(), Some(2));
}

#[test]
fn test_epic3_list_comprehension_template_rendering() {
    let conn = setup_seeded_db();
    insert_node(&conn, "fn:comp", "Function", json!({"name": "CompFn", "tags": ["security", "audit", "internal"]}));

    let rows_direct = execute_cypher(
        &conn,
        r#"
        MATCH (f:Function) WHERE f.name = 'CompFn'
        RETURN [t IN f.tags WHERE t <> 'audit' | toUpper(t)] AS activeTags
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows_direct.len(), 1);
    let tags = rows_direct[0]["activeTags"].as_str().unwrap();
    assert!(tags.contains("SECURITY") && tags.contains("INTERNAL") && !tags.contains("audit"), "{}", tags);

    let rows_collected = execute_cypher(
        &conn,
        r#"
        MATCH (f:Function)
        WITH collect(f.name) AS allNames
        RETURN [name IN allNames WHERE name STARTS WITH 'Comp' | toLower(name)] AS compNames
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows_collected.len(), 1);
    assert!(rows_collected[0]["compNames"].as_str().unwrap().contains("compfn"));
}

#[test]
fn test_direct_labels_generates_clean_sql_without_subqueries() {
    let compiled = compile_with_options(
        "MATCH (s1:Service)-[:CALLS]->(s2:Service)-[:USES_DB]->(d:Database) RETURN s1.name, s2.name, d.name LIMIT 50",
        BTreeMap::new(),
        v7_schema_config(),
    )
    .unwrap();
    assert!(!compiled.sql.contains("NOT EXISTS"), "{}", compiled.sql);
    assert!(compiled.sql.contains("s1.kind = 1"), "{}", compiled.sql);
    assert!(compiled.sql.contains("s2.kind = 1"), "{}", compiled.sql);
    assert!(compiled.sql.contains("d.kind = 7"), "{}", compiled.sql);
}

#[test]
fn test_arithmetic_addition_evaluates_numerically() {
    let conn = setup_seeded_db();
    insert_node(&conn, "fn:math", "Function", json!({"name": "MathFn", "start_line": 10, "end_line": 25}));

    let rows = execute_cypher(
        &conn,
        r#"
        MATCH (f:Function) WHERE f.name = 'MathFn'
        RETURN (f.end_line - f.start_line + 1) AS loc,
               'Length: ' + toString(f.end_line - f.start_line + 1) AS label
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["loc"].as_i64(), Some(16));
    assert_eq!(rows[0]["label"], "Length: 16");
}

#[test]
fn test_single_node_pattern_predicate_in_where_clause() {
    let conn = setup_seeded_db();
    insert_node(&conn, "es:users", "ExternalService", json!({"name": "UsersClient", "path": "/api/v1/users"}));
    insert_node(&conn, "es:orders", "ExternalService", json!({"name": "OrdersClient", "path": "/api/v1/orders"}));
    insert_node(&conn, "ep:users", "Endpoint", json!({"name": "UsersEndpoint", "path": "/api/v1/users"}));

    let rows_pattern = execute_cypher(
        &conn,
        r#"
        MATCH (es:ExternalService)
        WHERE NOT (:Endpoint { path: es.path })
        RETURN es.name AS name
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows_pattern.len(), 1);
    assert_eq!(rows_pattern[0]["name"], "OrdersClient");

    let rows_exists = execute_cypher(
        &conn,
        r#"
        MATCH (es:ExternalService)
        WHERE NOT exists((:Endpoint { path: es.path }))
        RETURN es.name AS name
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows_exists.len(), 1);
    assert_eq!(rows_exists[0]["name"], "OrdersClient");
}

#[test]
fn test_var_len_cte_pushes_where_predicate_into_anchor() {
    let conn = setup_seeded_db();
    insert_node(&conn, "fn:a", "Function", json!({"name": "StartFn"}));
    insert_node(&conn, "fn:b", "Function", json!({"name": "MidFn"}));
    insert_node(&conn, "fn:c", "Function", json!({"name": "EndFn"}));
    insert_edge(&conn, "fn:a", "fn:b", "CALLS", None);
    insert_edge(&conn, "fn:b", "fn:c", "CALLS", None);

    let cypher = "MATCH (a:Function)-[:CALLS*1..2]->(b:Function) WHERE a.name = 'StartFn' RETURN b.name AS name ORDER BY b.name";
    let compiled = compile_with_options(cypher, BTreeMap::new(), v7_schema_config()).unwrap();
    assert!(compiled.sql.contains("CROSS JOIN edges e"), "{}", compiled.sql);
    assert!(compiled.sql.contains("seed_n.name = 'StartFn'"), "{}", compiled.sql);

    let rows = execute_cypher(&conn, cypher, BTreeMap::new());
    let names: Vec<&str> = rows.iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["EndFn", "MidFn"]);
}

#[test]
fn test_var_len_cte_walks_backwards_when_only_end_node_constrained() {
    let conn = setup_seeded_db();
    insert_node(&conn, "fn:r1", "Function", json!({"name": "RootCaller"}));
    insert_node(&conn, "fn:r2", "Function", json!({"name": "DirectCaller"}));
    insert_node(&conn, "fn:r3", "Function", json!({"name": "LeafTarget"}));
    insert_edge(&conn, "fn:r1", "fn:r2", "CALLS", None);
    insert_edge(&conn, "fn:r2", "fn:r3", "CALLS", None);

    let cypher = "MATCH (caller)-[:CALLS*1..2]->(target:Function) WHERE target.name = 'LeafTarget' RETURN caller.name AS name ORDER BY caller.name";
    let compiled = compile_with_options(cypher, BTreeMap::new(), v7_schema_config()).unwrap();
    assert!(compiled.sql.contains("e.to_id = v.start_id"), "{}", compiled.sql);
    assert!(compiled.sql.contains("seed_n.name = 'LeafTarget'"), "{}", compiled.sql);

    let rows = execute_cypher(&conn, cypher, BTreeMap::new());
    let names: Vec<&str> = rows.iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["DirectCaller", "RootCaller"]);
}

#[test]
fn test_var_len_cte_supports_undirected_variable_length_path() {
    let conn = setup_seeded_db();
    insert_node(&conn, "fn:u1", "Function", json!({"name": "UpstreamCaller"}));
    insert_node(&conn, "fn:u2", "Function", json!({"name": "CenterHub"}));
    insert_node(&conn, "fn:u3", "Function", json!({"name": "DownstreamCallee"}));
    insert_edge(&conn, "fn:u1", "fn:u2", "CALLS", None);
    insert_edge(&conn, "fn:u2", "fn:u3", "CALLS", None);

    let rows = execute_cypher(
        &conn,
        r#"
        MATCH (a:Function {name: 'CenterHub'})-[:CALLS*1..1]-(b:Function)
        WHERE b.name <> 'CenterHub'
        RETURN DISTINCT b.name AS name
        ORDER BY name
        "#,
        BTreeMap::new(),
    );
    let names: Vec<&str> = rows.iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["DownstreamCallee", "UpstreamCaller"]);
}

#[test]
fn test_collect_compound_identifiers_preserves_has_label_and_list_slice_in_with_aggregation() {
    let conn = setup_seeded_db();
    insert_node(&conn, "svc:order", "Service", json!({"name": "OrderSvc", "tags": ["t1", "t2", "t3"]}));
    insert_node(&conn, "fn:op1", "Function", json!({"name": "Op1"}));
    insert_edge(&conn, "svc:order", "fn:op1", "CONTAINS", None);

    let rows = execute_cypher(
        &conn,
        r#"
        MATCH (s:Service)-[:CONTAINS]->(f:Function)
        WHERE s.name = 'OrderSvc'
        WITH s, count(f) AS fnCount
        RETURN CASE WHEN s:Service THEN s.tags[0..2] ELSE [] END AS slicedTags, fnCount
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["fnCount"].as_i64(), Some(1));
    let sliced = rows[0]["slicedTags"].as_str().unwrap();
    assert!(sliced.contains("t1") && sliced.contains("t2"), "{}", sliced);
}

#[test]
fn test_optional_match_multi_hop_with_conjuncts_across_multiple_hops_does_not_reference_right_tables_in_on_clause() {
    let conn = setup_seeded_db();
    insert_node(&conn, "proj:1", "Project", json!({"name": "ModA"}));
    insert_node(&conn, "proj:2", "Project", json!({"name": "ModB"}));
    insert_node(&conn, "proj:abs", "Project", json!({"name": "Abstractions"}));
    insert_edge(&conn, "proj:1", "proj:abs", "DEPENDS_ON", None);
    insert_edge(&conn, "proj:2", "proj:abs", "DEPENDS_ON", None);

    insert_node(&conn, "type:mgr", "Type", json!({"name": "IContentManager"}));
    insert_node(&conn, "fn:get", "Function", json!({"name": "GetAsync"}));
    insert_edge(&conn, "type:mgr", "fn:get", "HAS_METHOD", None);

    insert_node(&conn, "fn:caller1", "Function", json!({"name": "ActionA", "project_name": "ModA", "is_test": false}));
    insert_edge(&conn, "fn:caller1", "fn:get", "CALLS", None);

    let rows = execute_cypher(
        &conn,
        r#"
        MATCH (p:Project)-[:DEPENDS_ON]->(target:Project {name: 'Abstractions'})
        OPTIONAL MATCH (caller:Function)-[:CALLS]->(cm:Function)<-[:HAS_METHOD]-(t:Type {name: 'IContentManager'})
        WHERE caller.project_name = p.name AND caller.is_test = false AND cm.name IN ['GetAsync', 'CreateAsync']
        WITH p.name AS mod, count(caller) AS callCount
        WHERE callCount = 0
        RETURN mod
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["mod"], "ModB");

    let rev_rows = execute_cypher(
        &conn,
        r#"
        MATCH (p:Project)-[:DEPENDS_ON]->(target:Project {name: 'Abstractions'})
        OPTIONAL MATCH (t:Type {name: 'IContentManager'})-[:HAS_METHOD]->(cm:Function)<-[:CALLS]-(caller:Function)
        WHERE cm.name IN ['GetAsync', 'CreateAsync'] AND caller.project_name = p.name AND caller.is_test = false
        WITH p.name AS mod, count(DISTINCT caller.id) AS callCount
        WHERE callCount = 0
        RETURN count(mod) AS totalZero, collect(mod) AS mods
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rev_rows.len(), 1);
    assert_eq!(rev_rows[0]["totalZero"].as_i64(), Some(1));
    assert!(rev_rows[0]["mods"].as_str().unwrap().contains("ModB"));
}

#[test]
fn test_unaliased_return_items_use_canonical_cypher_column_names() {
    let conn = setup_seeded_db();
    let rows = execute_cypher(
        &conn,
        r#"
        MATCH (c:Type)-[r:HAS_METHOD]->(m:Function)
        WHERE c.name = 'OrderService'
        RETURN c.name, labels(c), type(r), count(DISTINCT m)
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 1);
    assert!(rows[0].contains_key("c.name"));
    assert!(rows[0].contains_key("labels(c)"));
    assert!(rows[0].contains_key("type(r)"));
    assert!(rows[0].contains_key("count(DISTINCT m)"));
    assert_eq!(rows[0]["c.name"], "OrderService");
    assert_eq!(rows[0]["type(r)"], "HAS_METHOD");
    assert_eq!(rows[0]["count(DISTINCT m)"].as_i64(), Some(3));
}

#[test]
fn test_exists_and_count_brace_subqueries_with_variable_length_paths() {
    let conn = setup_seeded_db();
    insert_node(&conn, "type:baseCtrl", "Type", json!({"name": "ControllerBase", "extends": "Object"}));
    insert_node(&conn, "type:adminCtrl", "Type", json!({"name": "AdminController", "extends": "ControllerBase"}));
    insert_node(&conn, "type:itemCtrl", "Type", json!({"name": "ItemController", "extends": "AdminController"}));
    insert_node(&conn, "fn:edit", "Function", json!({"name": "Edit"}));
    insert_edge(&conn, "type:itemCtrl", "type:adminCtrl", "INHERITS_FROM", None);
    insert_edge(&conn, "type:adminCtrl", "type:baseCtrl", "INHERITS_FROM", None);
    insert_edge(&conn, "type:itemCtrl", "fn:edit", "HAS_METHOD", None);

    let rows = execute_cypher(
        &conn,
        r#"
        MATCH (c:Type)-[:HAS_METHOD]->(fn:Function)
        WHERE EXISTS {
            MATCH (c)-[:INHERITS_FROM*1..5]->(b:Type)
            WHERE b.name IN ['Controller', 'ControllerBase'] OR b.extends CONTAINS 'Controller'
        }
        RETURN c.name AS cls, fn.name AS method, COUNT { (c)-[:HAS_METHOD]->(:Function) } AS methodCount
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["cls"], "ItemController");
    assert_eq!(rows[0]["method"], "Edit");
    assert_eq!(rows[0]["methodCount"].as_i64(), Some(1));
}

#[test]
fn test_with_collect_ancestors_where_any_quantifier_preserves_relationship_properties() {
    let conn = setup_seeded_db();
    insert_node(&conn, "type:baseDriver", "Type", json!({"name": "DisplayDriverBase"}));
    insert_node(&conn, "type:partDriver", "Type", json!({"name": "ContentPartDisplayDriver", "extends": "DisplayDriverBase"}));
    insert_node(&conn, "type:concreteDriver", "Type", json!({"name": "AutoroutePartDisplayDriver", "extends": "ContentPartDisplayDriver", "project_name": "OrchardCore.Autoroute"}));
    insert_node(&conn, "fn:update", "Function", json!({"name": "UpdateAsync"}));
    insert_node(&conn, "mem:session", "Member", json!({"name": "_session", "type": "YesSql.ISession"}));
    insert_edge(&conn, "type:concreteDriver", "type:partDriver", "INHERITS_FROM", None);
    insert_edge(&conn, "type:partDriver", "type:baseDriver", "INHERITS_FROM", None);
    insert_edge(&conn, "type:concreteDriver", "fn:update", "HAS_METHOD", None);
    insert_edge(&conn, "mem:session", "fn:update", "ACCESSED_BY", Some(json!({"operation": "QueryIndex, SaveAsync"})));

    let rows = execute_cypher(
        &conn,
        r#"
        MATCH (mem:Member)-[r:ACCESSED_BY]->(fn:Function)<-[:HAS_METHOD]-(c:Type)
        WHERE mem.type CONTAINS 'ISession'
        OPTIONAL MATCH (c)-[:INHERITS_FROM|IMPLEMENTS*1..6]->(anc:Type)
        WITH c, fn, mem, r, collect(DISTINCT anc.name) AS ancestors
        WHERE c.extends CONTAINS 'Controller'
           OR any(a IN ancestors WHERE a IN ['Controller', 'ControllerBase'] OR a CONTAINS 'DisplayDriver')
        RETURN c.project_name AS module, c.name AS class_name, fn.name AS method_name, mem.name AS member_name, r.operation AS operations
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["module"], "OrchardCore.Autoroute");
    assert_eq!(rows[0]["class_name"], "AutoroutePartDisplayDriver");
    assert_eq!(rows[0]["method_name"], "UpdateAsync");
    assert_eq!(rows[0]["member_name"], "_session");
    assert_eq!(rows[0]["operations"], "QueryIndex, SaveAsync");
}

#[test]
fn test_return_list_slice_over_collect_ungrouped_and_grouped_executes_cleanly() {
    let conn = setup_seeded_db();
    for i in 1..=7 {
        insert_node(
            &conn,
            &format!("proj:s{}", i),
            "Project",
            json!({"name": format!("Proj{}", i), "path": format!("src/Proj{}/Proj{}.csproj", i, i), "is_test": i >= 6}),
        );
    }

    let ungrouped = execute_cypher(
        &conn,
        r#"
        MATCH (p:Project)
        WHERE p.name STARTS WITH 'Proj'
        RETURN count(p) AS total,
               sum(CASE WHEN p.is_test = true THEN 1 ELSE 0 END) AS tests,
               collect(p.name)[0..5] AS sample_names,
               collect(p.path)[0..3] AS sample_paths
        "#,
        BTreeMap::new(),
    );
    assert_eq!(ungrouped.len(), 1);
    assert_eq!(ungrouped[0]["total"].as_i64(), Some(7));
    assert_eq!(ungrouped[0]["tests"].as_i64(), Some(2));
    let names: Vec<String> = serde_json::from_str(ungrouped[0]["sample_names"].as_str().unwrap()).unwrap();
    let paths: Vec<String> = serde_json::from_str(ungrouped[0]["sample_paths"].as_str().unwrap()).unwrap();
    assert_eq!(names.len(), 5);
    assert_eq!(paths.len(), 3);

    insert_node(&conn, "type:sliceCtrl", "Type", json!({"name": "SliceController"}));
    for i in 1..=4 {
        insert_node(&conn, &format!("fn:sliceM{}", i), "Function", json!({"name": format!("Action{}", i)}));
        insert_edge(&conn, "type:sliceCtrl", &format!("fn:sliceM{}", i), "HAS_METHOD", None);
    }

    let grouped = execute_cypher(
        &conn,
        r#"
        MATCH (c:Type {name: 'SliceController'})-[:HAS_METHOD]->(m:Function)
        RETURN c.name AS cls, collect(m.name)[0..2] AS sample_methods
        "#,
        BTreeMap::new(),
    );
    assert_eq!(grouped.len(), 1);
    assert_eq!(grouped[0]["cls"], "SliceController");
    let methods: Vec<String> = serde_json::from_str(grouped[0]["sample_methods"].as_str().unwrap()).unwrap();
    assert_eq!(methods.len(), 2);
}

#[test]
fn test_decomposed_optional_match_preserves_rel_variables_var_len_and_tail_anchors() {
    let conn = setup_seeded_db();
    insert_node(&conn, "type:authCtrl", "Type", json!({"name": "WorkflowTypeController", "attributes": "Authorize"}));
    insert_node(&conn, "fn:index", "Function", json!({"name": "Index", "visibility": "public", "attributes": "HttpGet"}));
    insert_node(&conn, "fn:helper", "Function", json!({"name": "EnsurePermissionAsync", "visibility": "private"}));
    insert_node(&conn, "fn:authTarget", "Function", json!({"name": "AuthorizeAsync"}));
    insert_node(&conn, "mem:authSvc1", "Member", json!({"name": "_authorizationService"}));
    insert_node(&conn, "mem:authSvc2", "Member", json!({"name": "_helperAuthService"}));

    insert_edge(&conn, "type:authCtrl", "fn:index", "HAS_METHOD", None);
    insert_edge(&conn, "fn:index", "fn:helper", "CALLS", None);
    insert_edge(&conn, "fn:helper", "fn:authTarget", "CALLS", None);
    insert_edge(&conn, "mem:authSvc1", "fn:index", "ACCESSED_BY", Some(json!({"operation": "AuthorizeAsync"})));
    insert_edge(&conn, "mem:authSvc2", "fn:helper", "ACCESSED_BY", Some(json!({"operation": "AuthorizeAsync"})));

    let rows = execute_cypher(
        &conn,
        r#"
        MATCH (c:Type)-[:HAS_METHOD]->(fn:Function)
        WHERE c.name = 'WorkflowTypeController' AND fn.visibility = 'public'
        OPTIONAL MATCH (fn)-[:CALLS*1..2]->(callee:Function)
        WHERE callee.name = 'AuthorizeAsync'
        OPTIONAL MATCH (m:Member)-[acc:ACCESSED_BY]->(fn)
        WHERE acc.operation CONTAINS 'AuthorizeAsync'
        OPTIONAL MATCH (fn)-[:CALLS]->(h:Function)<-[acc2:ACCESSED_BY]-(m2:Member)
        WHERE acc2.operation CONTAINS 'AuthorizeAsync'
        RETURN c.name AS ctrl,
               fn.name AS method,
               collect(DISTINCT callee.name) AS called_fn,
               collect(DISTINCT acc.operation) AS direct_mem_op,
               collect(DISTINCT h.name + ':' + acc2.operation) AS hop2_mem_op,
               count(DISTINCT acc) AS direct_acc_count
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["ctrl"], "WorkflowTypeController");
    assert_eq!(rows[0]["method"], "Index");
    assert_eq!(rows[0]["called_fn"], "[\"AuthorizeAsync\"]");
    assert_eq!(rows[0]["direct_mem_op"], "[\"AuthorizeAsync\"]");
    assert_eq!(rows[0]["hop2_mem_op"], "[\"EnsurePermissionAsync:AuthorizeAsync\"]");
    assert_eq!(rows[0]["direct_acc_count"].as_i64(), Some(1));
}

#[test]
fn test_list_concatenation_plus_operator_with_collect_and_any_quantifier() {
    let conn = setup_seeded_db();
    insert_node(&conn, "type:acctBase", "Type", json!({"name": "AccountBaseController", "extends": "Controller", "project_name": "OrchardCore.Users"}));
    insert_node(&conn, "type:extAuth", "Type", json!({"name": "ExternalAuthenticationsController", "extends": "AccountBaseController", "project_name": "OrchardCore.Users"}));
    insert_node(&conn, "type:tenantApi", "Type", json!({"name": "TenantApiController", "extends": "ControllerBase", "attributes": "ApiController", "project_name": "OrchardCore.Tenants"}));
    insert_node(&conn, "type:plainDto", "Type", json!({"name": "LoginViewModel", "project_name": "OrchardCore.Users"}));
    insert_edge(&conn, "type:extAuth", "type:acctBase", "INHERITS_FROM", None);

    let rows = execute_cypher(
        &conn,
        r#"
        MATCH (t:Type)
        WHERE t.project_name IN ['OrchardCore.Users', 'OrchardCore.Tenants']
        OPTIONAL MATCH (t)-[:INHERITS_FROM*1..5]->(b:Type)
        WITH t, collect(b.extends) + [t.extends] AS all_ext, collect(b.attributes) + [t.attributes] AS all_attr
        WHERE any(x IN all_ext WHERE x CONTAINS 'Controller')
           OR any(x IN all_attr WHERE x CONTAINS 'Controller')
        RETURN t.name AS cls
        ORDER BY cls
        "#,
        BTreeMap::new(),
    );
    let cls: Vec<&str> = rows.iter().map(|r| r["cls"].as_str().unwrap()).collect();
    assert_eq!(
        cls,
        vec![
            "AccountBaseController",
            "ExternalAuthenticationsController",
            "TenantApiController"
        ]
    );

    let lit_rows = execute_cypher(
        &conn,
        "MATCH (t:Type {name: 'AccountBaseController'}) RETURN ['a', 'b'] + ['c'] AS l1, ['x'] + 'y' AS l2",
        BTreeMap::new(),
    );
    assert_eq!(lit_rows.len(), 1);
    assert_eq!(lit_rows[0]["l1"], "[\"a\",\"b\",\"c\"]");
    assert_eq!(lit_rows[0]["l2"], "[\"x\",\"y\"]");
}

#[test]
fn test_non_aggregating_with_followed_by_return_collect_groups_by_return_keys_only() {
    let conn = setup_seeded_db();
    insert_node(&conn, "type:ctrl", "Type", json!({"name": "AdminController", "project_name": "ModA"}));
    insert_node(&conn, "fn:a1", "Function", json!({"name": "CreatePost"}));
    insert_node(&conn, "fn:a2", "Function", json!({"name": "DeletePost"}));
    insert_node(&conn, "fn:helper", "Function", json!({"name": "AuthorizeAsync"}));
    insert_edge(&conn, "type:ctrl", "fn:a1", "HAS_METHOD", None);
    insert_edge(&conn, "type:ctrl", "fn:a2", "HAS_METHOD", None);
    insert_edge(&conn, "fn:a1", "fn:helper", "CALLS", None);

    let rows = execute_cypher(
        &conn,
        r#"
        MATCH (c:Type {project_name: 'ModA'})-[:HAS_METHOD]->(m:Function)
        WITH c, m, EXISTS { MATCH (m)-[:CALLS]->(:Function {name: 'AuthorizeAsync'}) } AS hasAuth
        RETURN c.project_name AS mod, c.name AS cls, collect(m.name + ':' + toString(hasAuth)) AS actions
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["cls"], "AdminController");
    assert_eq!(rows[0]["actions"], "[\"CreatePost:1\",\"DeletePost:0\"]");
}

#[test]
fn test_var_len_cte_applies_max_path_traversals_limit() {
    let conn = setup_seeded_db();
    insert_node(&conn, "fn:p1", "Function", json!({"name": "Chain1"}));
    insert_node(&conn, "fn:p2", "Function", json!({"name": "Chain2"}));
    insert_node(&conn, "fn:p3", "Function", json!({"name": "Chain3"}));
    insert_node(&conn, "fn:p4", "Function", json!({"name": "Chain4"}));
    insert_edge(&conn, "fn:p1", "fn:p2", "CALLS", None);
    insert_edge(&conn, "fn:p2", "fn:p3", "CALLS", None);
    insert_edge(&conn, "fn:p3", "fn:p4", "CALLS", None);

    let mut cfg = v7_schema_config();
    cfg.max_path_traversals = 2;
    let cypher = "MATCH (a:Function {name: 'Chain1'})-[:CALLS*1..3]->(b:Function) RETURN b.name AS name";
    let compiled = compile_with_options(cypher, BTreeMap::new(), cfg.clone()).unwrap();
    assert!(compiled.sql.contains("LIMIT 2"), "{}", compiled.sql);

    let rows = execute_cypher_with_cfg(&conn, cypher, BTreeMap::new(), cfg);
    assert_eq!(rows.len(), 2);
}

#[test]
fn test_var_len_cte_prefers_forward_traversal_when_start_declared() {
    let conn = setup_seeded_db();
    insert_node(&conn, "fn:s1", "Function", json!({"name": "PublishingAsync"}));
    insert_node(&conn, "fn:d1", "Function", json!({"name": "DownstreamWorker"}));
    insert_edge(&conn, "fn:s1", "fn:d1", "CALLS", None);

    let cypher = r#"
        MATCH (m:Function) WHERE m.name = 'PublishingAsync'
        MATCH (m)-[:CALLS*1..2]->(downstream:Function)
        RETURN m.name AS caller, downstream.name AS callee
    "#;
    let compiled = compile_with_options(cypher, BTreeMap::new(), v7_schema_config()).unwrap();
    assert!(!compiled.sql.contains("e.to_id = v.start_id"), "{}", compiled.sql);
    assert!(compiled.sql.contains("e.from_id = v.end_id"), "{}", compiled.sql);
    let rows = execute_cypher(&conn, cypher, BTreeMap::new());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["callee"], "DownstreamWorker");
}

#[test]
fn test_pattern_comprehension_supports_node_and_rel_variable_projection() {
    let conn = setup_seeded_db();
    insert_node(&conn, "fn:pc_parent", "Function", json!({"name": "ParentFn"}));
    insert_node(&conn, "fn:pc_child1", "Function", json!({"name": "ChildFn1"}));
    insert_node(&conn, "fn:pc_child2", "Function", json!({"name": "ChildFn2"}));
    insert_edge(&conn, "fn:pc_parent", "fn:pc_child1", "CALLS", None);
    insert_edge(&conn, "fn:pc_parent", "fn:pc_child2", "CALLS", None);

    let rows = execute_cypher(
        &conn,
        r#"
        MATCH (fn:Function {name: 'ParentFn'})
        RETURN fn.name AS name,
               [(fn)-[:CALLS]->(m:Function) | m.name] AS called_names,
               [(fn)-[:CALLS]->(m:Function) | m] AS called_nodes,
               [(fn)-[r:CALLS]->(m:Function) | type(r)] AS rel_types
        "#,
        BTreeMap::new(),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["name"], "ParentFn");
    let called_names = rows[0]["called_names"].as_str().unwrap();
    assert!(called_names.contains("ChildFn1") && called_names.contains("ChildFn2"), "{}", called_names);
    assert!(rows[0]["rel_types"].as_str().unwrap().contains("CALLS"));
}

#[test]
fn test_ontology_inheritance_module_workload_cloud_and_db_schema() {
    let conn = setup_seeded_db();
    insert_node(&conn, "inh:svc", "Service", json!({"name": "PaymentsApi"}));
    insert_node(&conn, "inh:app", "App", json!({"name": "CheckoutWeb"}));
    insert_node(&conn, "inh:worker", "Worker", json!({"name": "SettlementWorker"}));
    insert_node(&conn, "inh:cli", "CliTool", json!({"name": "OpsCli"}));
    insert_node(&conn, "inh:lib", "Library", json!({"name": "SharedKernel"}));
    insert_node(&conn, "inh:suite", "TestSuite", json!({"name": "PaymentsTests"}));

    insert_node(&conn, "inh:es", "ExternalService", json!({"name": "StripeApi", "provider": "Stripe"}));
    insert_node(&conn, "inh:cloud", "Cloud", json!({"name": "Stripe", "provider": "Stripe"}));
    insert_edge(&conn, "inh:svc", "inh:es", "SERVICE_CALL", None);
    insert_edge(&conn, "inh:es", "inh:cloud", "HOSTED_IN", None);

    insert_node(&conn, "inh:db", "Database", json!({"name": "PostgreSQL.billing", "engine": "PostgreSQL"}));
    insert_node(&conn, "inh:sch", "DbSchema", json!({"name": "billing", "engine": "PostgreSQL"}));
    insert_node(&conn, "inh:tbl", "Table", json!({"name": "invoices", "schema": "billing"}));
    insert_edge(&conn, "inh:svc", "inh:db", "USES_DB", None);
    insert_edge(&conn, "inh:db", "inh:sch", "CONTAINS", None);
    insert_edge(&conn, "inh:sch", "inh:tbl", "CONTAINS", None);

    let workloads = execute_cypher(&conn, "MATCH (w:Workload) WHERE w.id STARTS WITH 'inh:' RETURN w.name AS name, labels(w) AS lbls ORDER BY w.name", BTreeMap::new());
    assert_eq!(workloads.len(), 4);
    let names: Vec<&str> = workloads.iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["CheckoutWeb", "OpsCli", "PaymentsApi", "SettlementWorker"]);
    let lbls = workloads[0]["lbls"].as_str().unwrap();
    assert!(lbls.contains("Workload") && lbls.contains("Module"), "{}", lbls);

    let modules = execute_cypher(&conn, "MATCH (m:Module) WHERE m.id STARTS WITH 'inh:' RETURN m.name AS name", BTreeMap::new());
    assert_eq!(modules.len(), 6);

    let where_wl = execute_cypher(&conn, "MATCH (n) WHERE n.id STARTS WITH 'inh:' AND n:Workload RETURN count(n) AS cnt", BTreeMap::new());
    assert_eq!(where_wl[0]["cnt"].as_i64(), Some(4));

    let any_lbl = execute_cypher(&conn, "MATCH (n) WHERE n.id STARTS WITH 'inh:' AND any(l IN labels(n) WHERE l = 'Module') RETURN count(n) AS cnt", BTreeMap::new());
    assert_eq!(any_lbl[0]["cnt"].as_i64(), Some(6));

    let cloud_flow = execute_cypher(&conn, "MATCH (w:Workload)-[:SERVICE_CALL]->(es:ExternalService)-[:HOSTED_IN]->(c:Cloud) RETURN w.name AS svc, es.name AS ext, c.name AS cloud", BTreeMap::new());
    assert_eq!(cloud_flow.len(), 1);
    assert_eq!(cloud_flow[0]["svc"], "PaymentsApi");
    assert_eq!(cloud_flow[0]["cloud"], "Stripe");

    let db_flow = execute_cypher(&conn, "MATCH (w:Workload)-[:USES_DB]->(d:Database)-[:CONTAINS]->(s:DbSchema)-[:CONTAINS]->(t:Table) RETURN w.name AS svc, s.name AS sch, t.name AS tbl", BTreeMap::new());
    assert_eq!(db_flow.len(), 1);
    assert_eq!(db_flow[0]["sch"], "billing");
    assert_eq!(db_flow[0]["tbl"], "invoices");
}

// --- SqliteCompilerPushdownTests.cs (4 tests) ---

fn setup_pushdown_db() -> Connection {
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
        CREATE INDEX idx_nodes_kind ON nodes(kind);
        CREATE UNIQUE INDEX idx_edges_from_kind_to ON edges(from_id, kind, to_id);
        CREATE INDEX idx_edges_to_kind_from ON edges(to_id, kind, from_id);
        CREATE INDEX idx_edges_kind_from_to ON edges(kind, from_id, to_id);
        "#,
    )
    .unwrap();

    insert_node(&conn, "p:1", "Project", json!({"name": "Orders"}));
    insert_node(&conn, "s:1", "Service", json!({"name": "OrdersApi"}));
    insert_node(&conn, "f:1", "Function", json!({"name": "SaveOrder", "file_path": "orders/Save.cs"}));
    insert_node(&conn, "t:1", "Table", json!({"name": "ORDERS", "schema": "billing"}));
    insert_node(&conn, "tp:1", "Topic", json!({"name": "order-created"}));

    insert_edge(&conn, "s:1", "t:1", "WRITES_TO", None);
    insert_edge(&conn, "f:1", "t:1", "READS_FROM", None);
    insert_edge(&conn, "s:1", "tp:1", "PUBLISHES_TO", None);
    conn
}

#[test]
fn labels_zero_in_and_equality_pushes_down_integer_kind_index_seek() {
    let conn = setup_pushdown_db();
    let cypher = "MATCH (n) WHERE labels(n)[0] IN ['Project', 'Service'] OR labels(n)[0] = 'Topic' RETURN n.id AS id ORDER BY id";
    let compiled = compile_with_options(cypher, BTreeMap::new(), v7_schema_config()).unwrap();

    assert!(compiled.sql.contains("n.kind IN ("), "{}", compiled.sql);
    assert!(compiled.sql.contains("n.kind = 8"), "{}", compiled.sql);
    let plan = explain_plan(&conn, &compiled.sql);
    assert!(plan.contains("idx_nodes_kind"), "plan: {}", plan);

    let rows = execute_cypher(&conn, cypher, BTreeMap::new());
    let ids: Vec<&str> = rows.iter().map(|r| r["id"].as_str().unwrap()).collect();
    assert_eq!(ids, vec!["p:1", "s:1", "tp:1"]);
}

#[test]
fn count_anonymous_relationships_scans_edges_without_node_joins() {
    let conn = setup_pushdown_db();
    let cypher = "MATCH ()-[r]->() RETURN count(r) AS cnt";
    let compiled = compile_with_options(cypher, BTreeMap::new(), v7_schema_config()).unwrap();

    assert!(!compiled.sql.contains("JOIN nodes"), "{}", compiled.sql);
    let rows = execute_cypher(&conn, cypher, BTreeMap::new());
    assert_eq!(rows[0]["cnt"].as_i64(), Some(3));
}

#[test]
fn group_by_labels_zero_and_count_node_uses_covering_kind_index() {
    let conn = setup_pushdown_db();
    let cypher = "MATCH (n) RETURN labels(n)[0] AS k, count(n) AS c ORDER BY c DESC";
    let compiled = compile_with_options(cypher, BTreeMap::new(), v7_schema_config()).unwrap();

    assert!(compiled.sql.contains("GROUP BY n.kind"), "{}", compiled.sql);
    assert!(compiled.sql.contains("COUNT(n.nid)"), "{}", compiled.sql);
    let plan = explain_plan(&conn, &compiled.sql);
    assert!(plan.contains("COVERING INDEX idx_nodes_kind"), "plan: {}", plan);

    let rows = execute_cypher(&conn, cypher, BTreeMap::new());
    assert_eq!(rows.len(), 5);
}

#[test]
fn unconstrained_head_to_constrained_target_anchors_on_constrained_target() {
    let conn = setup_pushdown_db();
    let cypher = "MATCH (n)-[r:READS_FROM|WRITES_TO]->(t:Table) RETURN n.id AS src, t.name AS tbl, type(r) AS rel ORDER BY src";
    let compiled = compile_with_options(cypher, BTreeMap::new(), v7_schema_config()).unwrap();

    assert!(compiled.sql.starts_with("SELECT"), "{}", compiled.sql);
    assert!(compiled.sql.contains("FROM nodes t"), "{}", compiled.sql);

    let rows = execute_cypher(&conn, cypher, BTreeMap::new());
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["src"], "f:1");
    assert_eq!(rows[1]["src"], "s:1");
}

#[test]
fn item_at_string_key_escapes_json_path_against_sql_injection() {
    let conn = setup_pushdown_db();
    let cypher = r#"MATCH (n:Project) RETURN n["a') UNION SELECT sql FROM sqlite_master --"] AS x"#;
    let compiled = compile_with_options(cypher, BTreeMap::new(), v7_schema_config())
        .expect("compile item_at");
    assert!(
        compiled.sql.contains(r#"'$."a'') UNION SELECT sql FROM sqlite_master --"'"#),
        "expected properly escaped quoted JSON path, got: {}",
        compiled.sql
    );
    let rows = execute_cypher(&conn, cypher, BTreeMap::new());
    assert_eq!(rows.len(), 1);
    assert!(rows[0]["x"].is_null(), "expected NULL, got {:?}", rows[0]["x"]);
}

#[test]
fn node_in_string_list_executes_without_malformed_json_error() {
    let conn = setup_pushdown_db();
    let cypher = "MATCH (n:Function) WHERE n IN ['f:1', 'missing'] RETURN n.id AS id";
    let rows = execute_cypher(&conn, cypher, BTreeMap::new());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], "f:1");
}

#[test]
fn compound_aggregation_lifting_preserves_non_agg_node_references() {
    let conn = setup_pushdown_db();
    let cypher = "MATCH (n:Function)-[:READS_FROM]->(t:Table) WITH n.name AS fnName, collect(t.name) + [n.name] AS allNames RETURN fnName, allNames";
    let rows = execute_cypher(&conn, cypher, BTreeMap::new());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["fnName"], "SaveOrder");
    let all = rows[0]["allNames"].as_str().expect("json array string");
    assert!(all.contains("SaveOrder"), "allNames={all}");
}

#[test]
fn arithmetic_subtraction_of_negated_paren_is_not_parsed_as_pattern() {
    let conn = setup_pushdown_db();
    let cypher = "MATCH (n:Project) WITH 10 AS a, 3 AS b RETURN (a) - -(b) AS sum LIMIT 1";
    let rows = execute_cypher(&conn, cypher, BTreeMap::new());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["sum"].as_i64(), Some(13));
}

#[test]
fn labels_zero_comparison_preserves_case_sensitivity() {
    let conn = setup_pushdown_db();
    let cypher = "MATCH (n) WHERE labels(n)[0] = 'function' RETURN count(n) AS cnt";
    let rows = execute_cypher(&conn, cypher, BTreeMap::new());
    assert_eq!(rows[0]["cnt"].as_i64(), Some(0));
}

fn explain_query_plan(conn: &Connection, cypher: &str) -> Vec<String> {
    let compiled = compile_with_options(cypher, BTreeMap::new(), v7_schema_config())
        .unwrap_or_else(|e| panic!("compile failed: {e}\nQuery:\n{cypher}"));
    let mut stmt = conn
        .prepare(&format!("EXPLAIN QUERY PLAN {}", compiled.sql))
        .unwrap_or_else(|e| panic!("EXPLAIN failed: {e}\nSQL:\n{}", compiled.sql));
    stmt.query_map([], |row| row.get::<_, String>(3))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

#[test]
fn undirected_optional_match_avoids_cartesian_product_and_preserves_semantics() {
    let conn = setup_seeded_db();
    insert_node(&conn, "tbl:apikey", "Table", json!({"name": "api_key"}));
    insert_node(&conn, "tbl:orphan", "Table", json!({"name": "orphan_key"}));
    insert_node(&conn, "ty:apikey", "Type", json!({"name": "ApiKeyEntity"}));
    insert_node(&conn, "ty:other", "Type", json!({"name": "ApiKeyDto"}));
    insert_node(&conn, "fn:reader", "Function", json!({"name": "ReadApiKey"}));

    // Outgoing edge Table -> Type
    insert_edge(&conn, "tbl:apikey", "ty:apikey", "IMPLEMENTED_BY", None);
    // Incoming edge Type -> Table
    insert_edge(&conn, "ty:other", "tbl:apikey", "DEPENDS_ON", None);
    // Non-matching edge Function -> Table (must NOT produce (tbl:orphan, r, NULL)!)
    insert_edge(&conn, "fn:reader", "tbl:orphan", "READS_FROM", None);

    let cypher = r#"
        MATCH (t:Table)
        OPTIONAL MATCH (t)-[r]-(ty:Type)
        RETURN t.name AS tbl, type(r) AS rel, ty.name AS tyName
        ORDER BY tbl ASC, tyName ASC
    "#;

    let plan = explain_query_plan(&conn, cypher);
    assert!(
        !plan.iter().any(|p| p.contains("MATERIALIZE SUBQUERY")),
        "undirected OPTIONAL MATCH must not materialize full-graph subquery, plan={plan:?}"
    );
    assert!(
        !plan.iter().any(|p| p == "SCAN r"),
        "undirected OPTIONAL MATCH must not full-scan edges (Cartesian product), plan={plan:?}"
    );

    let rows = execute_cypher(&conn, cypher, BTreeMap::new());
    // tbl:apikey matches both outgoing IMPLEMENTED_BY and incoming DEPENDS_ON;
    // tbl:orphan has only a Function edge (not Type), so both rel and tyName must be NULL.
    assert_eq!(rows.len(), 3, "rows={rows:?}");
    let orphan = rows.iter().find(|r| r["tbl"] == "orphan_key").unwrap();
    assert!(orphan["rel"].is_null(), "orphan rel must be NULL: {orphan:?}");
    assert!(orphan["tyName"].is_null(), "orphan tyName must be NULL: {orphan:?}");

    let mut apikey_pairs: Vec<(String, String)> = rows
        .iter()
        .filter(|r| r["tbl"] == "api_key")
        .map(|r| {
            (
                r["rel"].as_str().unwrap().to_string(),
                r["tyName"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    apikey_pairs.sort();
    assert_eq!(
        apikey_pairs,
        vec![
            ("DEPENDS_ON".to_string(), "ApiKeyDto".to_string()),
            ("IMPLEMENTED_BY".to_string(), "ApiKeyEntity".to_string()),
        ]
    );
}

#[test]
fn undirected_optional_match_reverse_anchor_and_multihop_avoid_cartesian_product() {
    let conn = setup_seeded_db();
    insert_node(&conn, "tbl:apikey", "Table", json!({"name": "api_key"}));
    insert_node(&conn, "tbl:orphan", "Table", json!({"name": "orphan_key"}));
    insert_node(&conn, "ty:apikey", "Type", json!({"name": "ApiKeyEntity"}));
    insert_node(&conn, "fn:verify", "Function", json!({"name": "VerifyKey"}));
    insert_edge(&conn, "tbl:apikey", "ty:apikey", "IMPLEMENTED_BY", None);
    insert_edge(&conn, "ty:apikey", "fn:verify", "HAS_METHOD", None);

    // Reverse anchor: `(ty:Type)-[r]-(t)` where `t` is pre-existing.
    let cypher_rev = r#"
        MATCH (t:Table)
        OPTIONAL MATCH (ty:Type)-[r]-(t)
        RETURN t.name AS tbl, type(r) AS rel, ty.name AS tyName
        ORDER BY tbl ASC
    "#;
    let plan_rev = explain_query_plan(&conn, cypher_rev);
    assert!(
        !plan_rev.iter().any(|p| p.contains("MATERIALIZE SUBQUERY") || p == "SCAN r"),
        "reverse undirected OPTIONAL MATCH plan={plan_rev:?}"
    );
    let rows_rev = execute_cypher(&conn, cypher_rev, BTreeMap::new());
    assert_eq!(rows_rev.len(), 2, "rows_rev={rows_rev:?}");
    assert_eq!(rows_rev[0]["tbl"], "api_key");
    assert_eq!(rows_rev[0]["rel"], "IMPLEMENTED_BY");
    assert_eq!(rows_rev[0]["tyName"], "ApiKeyEntity");
    assert_eq!(rows_rev[1]["tbl"], "orphan_key");
    assert!(rows_rev[1]["rel"].is_null());
    assert!(rows_rev[1]["tyName"].is_null());

    // Multi-hop undirected OPTIONAL MATCH (uses parenthesized LEFT JOIN).
    let cypher_multi = r#"
        MATCH (t:Table)
        OPTIONAL MATCH (t)-[r]-(ty:Type)-[:HAS_METHOD]->(m:Function)
        RETURN t.name AS tbl, ty.name AS tyName, m.name AS fnName
        ORDER BY tbl ASC
    "#;
    let plan_multi = explain_query_plan(&conn, cypher_multi);
    assert!(
        !plan_multi.iter().any(|p| p == "SCAN r"),
        "multi-hop undirected OPTIONAL MATCH must not Cartesian-scan edges, plan={plan_multi:?}"
    );
    let rows_multi = execute_cypher(&conn, cypher_multi, BTreeMap::new());
    assert_eq!(rows_multi.len(), 2, "rows_multi={rows_multi:?}");
    assert_eq!(rows_multi[0]["tbl"], "api_key");
    assert_eq!(rows_multi[0]["tyName"], "ApiKeyEntity");
    assert_eq!(rows_multi[0]["fnName"], "VerifyKey");
    assert_eq!(rows_multi[1]["tbl"], "orphan_key");
    assert!(rows_multi[1]["tyName"].is_null());
    assert!(rows_multi[1]["fnName"].is_null());
}
