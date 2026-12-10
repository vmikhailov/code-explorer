#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::collections::BTreeMap;
use std::sync::Arc;

use cypher_sql::{
    clickhouse_schema_config, compile, compile_with_options, compile_with_schema,
    default_schema_config, postgres_schema_config, SchemaConfig, Value,
};
use rusqlite::Connection;
use serde_json::json;

fn setup_memory_db() -> Connection {
    let conn = Connection::open_in_memory().expect("open sqlite");
    conn.execute_batch(
        "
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
        CREATE INDEX idx_edges_from ON edges(from_id);
        CREATE INDEX idx_edges_to ON edges(to_id);
        CREATE INDEX idx_edges_kind ON edges(kind);
        CREATE INDEX idx_nodes_kind ON nodes(kind);
        ",
    )
    .expect("create schema");
    conn
}

// --- Core compilation tests (cyphersql_test.go) ---

#[test]
fn test_compile_simple_match() {
    let cypher = "MATCH (n:Type) WHERE n.name = $name RETURN n.name AS name, n.symbol AS fullName";
    let compiled = compile(cypher).expect("compile");
    assert!(compiled.sql.contains("FROM nodes n"), "{}", compiled.sql);
    assert!(
        compiled.sql.contains("json_extract(n.properties, '$.name')"),
        "{}",
        compiled.sql
    );
    assert!(compiled.sql.contains("@name"), "{}", compiled.sql);
}

#[test]
fn test_compile_relationship_traversal() {
    let cypher = "
        MATCH (a:Function)-[r:CALLS]->(b:Function)
        RETURN a.name AS caller, type(r) AS relType, b.name AS callee
    ";
    let compiled = compile(cypher).expect("compile");
    assert!(
        compiled
            .sql
            .contains("JOIN edges r ON r.from_id = a.id AND r.kind = 'CALLS'"),
        "{}",
        compiled.sql
    );
    assert!(compiled.sql.contains("r.kind"), "{}", compiled.sql);
}

#[test]
fn test_compile_relationship_functions_and_direct_props() {
    let cypher = "
        MATCH (a:Function)-[r:ASYNC_CALL]->(b:Function)
        RETURN r.via AS via, r.call_chain AS chain, startNode(r) AS src, endNode(r) AS dst, properties(r) AS props
    ";
    let compiled = compile(cypher).expect("compile");
    assert!(compiled
        .sql
        .contains("json_extract(r.properties, '$.via')"));
    assert!(compiled.sql.contains("r.from_id"));
    assert!(compiled.sql.contains("r.to_id"));
    assert!(compiled.sql.contains("json(r.properties)"));
}

#[test]
fn test_compile_cartesian_product_decomposition() {
    let cypher = "
        MATCH (p:Project) WHERE p.name = 'MyApi'
        OPTIONAL MATCH (p)-[:CONTAINS]->(ep:Endpoint)
        OPTIONAL MATCH (p)-[:USES_DB]->(db:Database)
        RETURN p.name, collect(ep.name) AS eps, collect(db.name) AS dbs
    ";
    let compiled = compile(cypher).expect("compile");
    assert!(!compiled.sql.contains("LEFT JOIN nodes ep"));
    assert!(!compiled.sql.contains("LEFT JOIN nodes db"));
    assert!(compiled.sql.contains("(SELECT json_group_array("));
}

#[test]
fn test_compile_path_predicates_and_quantifiers() {
    let cypher = "
        MATCH (a:Function)
        WHERE EXISTS((a)-[:CALLS]->(:Function)) AND any(t IN a.tags WHERE t = 'security')
        RETURN a.name AS name
    ";
    let compiled = compile(cypher).expect("compile");
    assert!(compiled.sql.contains("EXISTS (SELECT 1 FROM"));
    assert!(compiled.sql.contains("json_each(CASE WHEN json_valid("));
}

#[test]
fn test_compile_case_expression_and_strings() {
    let cypher = "
        MATCH (s:Service)
        RETURN s.name AS name,
               CASE WHEN s.tier = 1 THEN 'critical' WHEN s.tier = 2 THEN 'standard' ELSE 'low' END AS priority,
               toLower(s.name) AS lowerName,
               coalesce(s.description, 'none') AS desc
        ORDER BY s.name ASC
        LIMIT 10 OFFSET 5
    ";
    let compiled = compile(cypher).expect("compile");
    assert!(compiled.sql.contains("CASE WHEN"));
    assert!(compiled.sql.contains("lower("));
    assert!(compiled.sql.contains("COALESCE("));
    assert!(compiled.sql.contains("LIMIT 10"));
    assert!(compiled.sql.contains("OFFSET 5"));
}

#[test]
fn test_execution_in_memory_sqlite() {
    let db = setup_memory_db();
    db.execute_batch(
        r#"
        INSERT INTO nodes VALUES ('proj:1', 'Project', '{"name":"OrdersService","project_type":"go","tags":["production","core"]}');
        INSERT INTO nodes VALUES ('ep:1', 'Endpoint', '{"name":"POST /orders"}');
        INSERT INTO nodes VALUES ('ep:2', 'Endpoint', '{"name":"GET /orders/:id"}');
        INSERT INTO nodes VALUES ('db:1', 'Database', '{"name":"orders_pg"}');
        INSERT INTO nodes VALUES ('db:2', 'Database', '{"name":"redis_cache"}');
        INSERT INTO nodes VALUES ('fn:1', 'Function', '{"name":"HandleOrder"}');
        INSERT INTO nodes VALUES ('fn:2', 'Function', '{"name":"SaveToDB"}');

        INSERT INTO edges VALUES ('proj:1', 'ep:1', 'CONTAINS', '{"via":"http"}');
        INSERT INTO edges VALUES ('proj:1', 'ep:2', 'CONTAINS', '{"via":"http"}');
        INSERT INTO edges VALUES ('proj:1', 'db:1', 'USES_DB', '{}');
        INSERT INTO edges VALUES ('proj:1', 'db:2', 'USES_DB', '{}');
        INSERT INTO edges VALUES ('fn:1', 'fn:2', 'CALLS', '{"call_chain":"HandleOrder->SaveToDB","via":"direct"}');
        "#,
    )
    .expect("seed");

    // 1. Multi-branch OPTIONAL MATCH decomposition
    let q1 = "
        MATCH (p:Project) WHERE p.name = 'OrdersService'
        OPTIONAL MATCH (p)-[:CONTAINS]->(ep:Endpoint)
        OPTIONAL MATCH (p)-[:USES_DB]->(db:Database)
        RETURN p.name AS project, collect(ep.name) AS eps, collect(db.name) AS dbs, count(ep) AS epCount
    ";
    let c1 = compile(q1).expect("compile q1");
    let (project, eps_json, dbs_json, ep_count): (String, String, String, i64) = db
        .query_row(&c1.sql, [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .expect("exec q1");
    assert_eq!(project, "OrdersService");
    assert_eq!(ep_count, 2);
    let eps: Vec<String> = serde_json::from_str(&eps_json).unwrap();
    let dbs: Vec<String> = serde_json::from_str(&dbs_json).unwrap();
    assert_eq!(eps, vec!["POST /orders", "GET /orders/:id"]);
    assert_eq!(dbs, vec!["orders_pg", "redis_cache"]);

    // 2. Relationship functions and predicates
    let q2 = "
        MATCH (a:Function)-[r:CALLS]->(b:Function)
        WHERE EXISTS((a)-[:CALLS]->(b))
        RETURN a.name AS caller, b.name AS callee, type(r) AS relType, r.via AS via, r.call_chain AS chain
    ";
    let c2 = compile(q2).expect("compile q2");
    let row: (String, String, String, String, String) = db
        .query_row(&c2.sql, [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .expect("exec q2");
    assert_eq!(
        row,
        (
            "HandleOrder".to_string(),
            "SaveToDB".to_string(),
            "CALLS".to_string(),
            "direct".to_string(),
            "HandleOrder->SaveToDB".to_string()
        )
    );

    // 3. Quantifier predicates
    let q3 = "
        MATCH (p:Project)
        WHERE any(t IN p.tags WHERE t = 'production') AND none(t IN p.tags WHERE t = 'deprecated')
        RETURN p.name AS name
    ";
    let c3 = compile(q3).expect("compile q3");
    let name: String = db.query_row(&c3.sql, [], |r| r.get(0)).expect("exec q3");
    assert_eq!(name, "OrdersService");
}

#[test]
fn test_custom_schema_and_label_resolver() {
    let mut cfg = SchemaConfig {
        nodes_table: "graph_vertices".into(),
        edges_table: "graph_relationships".into(),
        node_id_col: "vertex_id".into(),
        node_kind_col: "label".into(),
        node_props_col: "data".into(),
        edge_from_col: "src_vertex".into(),
        edge_to_col: "dst_vertex".into(),
        edge_kind_col: "type".into(),
        edge_props_col: "metadata".into(),
        ..default_schema_config()
    };

    let cypher = "
        MATCH (a:Person)-[r:FRIENDS_WITH]->(b:Person)
        WHERE a.age > 21
        RETURN a.name AS friend1, b.name AS friend2, r.since AS met
    ";
    let compiled = compile_with_schema(cypher, cfg.clone()).expect("compile");
    assert!(compiled.sql.contains("FROM graph_vertices a"));
    assert!(compiled.sql.contains("a.label = 'Person'"));
    assert!(compiled
        .sql
        .contains("JOIN graph_relationships r ON r.src_vertex = a.vertex_id AND r.type = 'FRIENDS_WITH'"));
    assert!(compiled
        .sql
        .contains("JOIN graph_vertices b ON b.vertex_id = r.dst_vertex"));
    assert!(compiled.sql.contains("json_extract(a.data, '$.age')"));
    assert!(compiled.sql.contains("json_extract(r.metadata, '$.since')"));

    cfg = default_schema_config();
    cfg.label_resolver = Some(Arc::new(|node_var, label| {
        if label == "Special" {
            Some(format!("{}.kind IN ('VIP', 'Admin')", node_var))
        } else {
            None
        }
    }));
    let c2 = compile_with_schema("MATCH (u:Special) RETURN u.name", cfg).expect("compile");
    assert!(c2.sql.contains("u.kind IN ('VIP', 'Admin')"));
}

#[test]
fn test_utf8_and_non_ascii() {
    let db = setup_memory_db();
    db.execute_batch(
        r#"
        INSERT INTO nodes VALUES
            ('p:anton', 'Person', '{"name": "Антон", "city": "İstanbul"}'),
            ('p:slava', 'Person', '{"name": "Вячеслав", "city": "München"}');
        "#,
    )
    .expect("seed");

    let c1 = compile("MATCH (p:Person {name: 'Антон'}) RETURN p.name AS name").unwrap();
    let n1: String = db.query_row(&c1.sql, [], |r| r.get(0)).unwrap();
    assert_eq!(n1, "Антон");

    let c2 = compile("MATCH (p:Person) WHERE p.city = 'İstanbul' RETURN p.name AS name").unwrap();
    let n2: String = db.query_row(&c2.sql, [], |r| r.get(0)).unwrap();
    assert_eq!(n2, "Антон");

    let c3 = compile("MATCH (p:Person) WHERE p.name CONTAINS 'нто' RETURN p.name AS name").unwrap();
    let n3: String = db.query_row(&c3.sql, [], |r| r.get(0)).unwrap();
    assert_eq!(n3, "Антон");
}

#[test]
fn test_clickhouse_dialect_comprehensive() {
    let cfg = clickhouse_schema_config();

    let c1 = compile_with_schema(
        "
        MATCH (v:Vehicle {id: $vehicleId})-[r:HAS_PART]->(p:ObservedPart)
        WHERE p.mass_kg > 1.5 AND r.quantity >= 2
        RETURN v.model AS model,
               count(p) AS partCount,
               count(r) AS relCount,
               sum(p.cost_eur) AS totalCost,
               avg(p.mass_kg) AS avgMass,
               toInteger(p.tier) AS tierInt,
               toFloat(p.weight) AS weightFloat,
               toString(p.code) AS codeStr
        ",
        cfg.clone(),
    )
    .expect("compile ch1");

    for snip in [
        "{vehicleId:String}",
        "JSONExtractFloat(p.properties, 'mass_kg') > 1.5",
        "JSONExtractFloat(r.properties, 'quantity') >= 2",
        "COUNT(r.from_id)",
        "sum(JSONExtractFloat(p.properties, 'cost_eur'))",
        "avg(JSONExtractFloat(p.properties, 'mass_kg'))",
        "toInt64OrZero(JSONExtractFloat(p.properties, 'tier'))",
        "toFloat64OrZero(JSONExtractFloat(p.properties, 'weight'))",
        "toString(JSONExtractString(p.properties, 'code'))",
    ] {
        assert!(c1.sql.contains(snip), "missing {} in:\n{}", snip, c1.sql);
    }
    assert!(!c1.sql.contains(".rowid"));

    let c2 = compile_with_schema(
        "MATCH p = (v:Vehicle {id: 'v:1'})-[:HAS_ASSEMBLY*1..4]->(part:Component) RETURN nodes(p) AS pathNodes, length(p) AS hops",
        cfg.clone(),
    )
    .expect("compile ch2");
    assert!(c2.sql.contains("position(v.trail,"));
    assert!(!c2.sql.contains("instr("));
    assert!(c2.sql.contains("[_r1.start_id, _r1.end_id]"));

    let c3 = compile_with_schema(
        "
        MATCH (n:Component {id: 'c:1'})-[r:CONNECTS]->(m:Component)
        RETURN n, r, keys(n) AS propKeys,
               [x IN n.tags WHERE x <> 'legacy' | x] AS activeTags,
               reduce(total = 0, x IN n.costs | total + x) AS sumCosts
        ",
        cfg,
    )
    .expect("compile ch3");
    assert!(c3.sql.contains("JSONExtractKeys(n.properties)"));
    assert!(c3.sql.contains("arraySum(JSONExtract("));
    assert!(!c3.sql.contains("json_object"));
    assert!(!c3.sql.contains("json_each"));
}

// --- Parity features (parity_features_test.go) ---

#[test]
fn test_parity_unwind_union_call_shortest_path_map_proj_reduce_keys() {
    let db = setup_memory_db();
    db.execute_batch(
        r#"
        INSERT INTO nodes VALUES
            ('p1', 'Person', '{"name": "Alice", "hobbies": ["reading", "hiking"]}'),
            ('p2', 'Person', '{"name": "Bob", "hobbies": ["gaming"]}'),
            ('s1', 'Service', '{"name": "AuthService", "env": "prod", "tier": "gold", "active": true}'),
            ('s2', 'Service', '{"name": "CommonName"}'),
            ('d1', 'Database', '{"name": "CommonName"}'),
            ('d2', 'Database', '{"name": "MainDB"}'),
            ('A', 'Node', '{"name": "A"}'),
            ('B', 'Node', '{"name": "B"}'),
            ('C', 'Node', '{"name": "C"}'),
            ('D', 'Node', '{"name": "D"}'),
            ('E', 'Node', '{"name": "E"}');
        INSERT INTO edges VALUES
            ('A', 'B', 'NEXT', '{}'),
            ('B', 'C', 'NEXT', '{}'),
            ('A', 'D', 'NEXT', '{}'),
            ('D', 'E', 'NEXT', '{}'),
            ('E', 'C', 'NEXT', '{}');
        "#,
    )
    .expect("seed");

    // UNWIND standalone
    let c = compile("UNWIND [10, 20, 30] AS x RETURN x ORDER BY x DESC").unwrap();
    let mut stmt = db.prepare(&c.sql).unwrap();
    let vals: Vec<i64> = stmt
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert_eq!(vals, vec![30, 20, 10]);

    // UNWIND with MATCH
    let c = compile("MATCH (p:Person) UNWIND p.hobbies AS hobby RETURN p.name AS name, hobby ORDER BY name, hobby").unwrap();
    let mut stmt = db.prepare(&c.sql).unwrap();
    let rows: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert_eq!(
        rows,
        vec![
            ("Alice".into(), "hiking".into()),
            ("Alice".into(), "reading".into()),
            ("Bob".into(), "gaming".into())
        ]
    );

    // UNION vs UNION ALL
    let c_union = compile("MATCH (s:Service) RETURN s.name AS name UNION MATCH (d:Database) RETURN d.name AS name").unwrap();
    let mut stmt = db.prepare(&c_union.sql).unwrap();
    let count_union = stmt.query_map([], |r| r.get::<_, String>(0)).unwrap().count();
    assert_eq!(count_union, 3);

    let c_union_all = compile("MATCH (s:Service) RETURN s.name AS name UNION ALL MATCH (d:Database) RETURN d.name AS name").unwrap();
    let mut stmt = db.prepare(&c_union_all.sql).unwrap();
    let count_all = stmt.query_map([], |r| r.get::<_, String>(0)).unwrap().count();
    assert_eq!(count_all, 4);

    // shortestPath
    let c_sp = compile("MATCH p = shortestPath((a:Node {id: 'A'})-[:NEXT*1..5]->(c:Node {id: 'C'})) RETURN a.name, c.name, length(p)").unwrap();
    assert!(c_sp.sql.contains("min(depth)"));
    let (_, _, depth): (String, String, i64) = db
        .query_row(&c_sp.sql, [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap();
    assert_eq!(depth, 2);

    // Map projection
    let c_mp = compile("MATCH (s:Service {id: 's1'}) RETURN s { .name, .env, role: 'backend', port: 8080 } AS svcMap").unwrap();
    let raw: String = db.query_row(&c_mp.sql, [], |r| r.get(0)).unwrap();
    let parsed: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(parsed["name"], "AuthService");
    assert_eq!(parsed["env"], "prod");
    assert_eq!(parsed["role"], "backend");
    assert_eq!(parsed["port"], 8080);

    // HasLabel in WHERE
    let c_hl = compile("MATCH (n) WHERE n:Service AND n.id = 's1' RETURN n.name").unwrap();
    let hl_name: String = db.query_row(&c_hl.sql, [], |r| r.get(0)).unwrap();
    assert_eq!(hl_name, "AuthService");

    // reduce
    let c_red = compile("RETURN reduce(total = 50, x IN [10, 20, 30] | total + x) AS sumResult").unwrap();
    let total: i64 = db.query_row(&c_red.sql, [], |r| r.get(0)).unwrap();
    assert_eq!(total, 110);

    // keys(n)
    let c_keys = compile("MATCH (s:Service {id: 's1'}) RETURN keys(s) AS propKeys").unwrap();
    let keys_raw: String = db.query_row(&c_keys.sql, [], |r| r.get(0)).unwrap();
    let keys: Vec<String> = serde_json::from_str(&keys_raw).unwrap();
    assert_eq!(keys.len(), 4);
}

// --- Varlen, cycle prevention, anchor protection (varlen_test.go & security_and_hops_test.go) ---

#[test]
fn test_varlen_and_security() {
    let db = setup_memory_db();
    db.execute_batch(
        r#"
        INSERT INTO nodes VALUES ('p:anton', 'Person', '{"name": "Anton"}');
        INSERT INTO nodes VALUES ('p:slava', 'Person', '{"name": "Slava"}');
        INSERT INTO nodes VALUES ('apt:1', 'Apartment', '{"name": "Istanbul Apt"}');
        INSERT INTO nodes VALUES ('p:bob', 'Person', '{"name": "Bob"}');
        INSERT INTO nodes VALUES ('p:carol', 'Person', '{"name": "Carol"}');

        INSERT INTO edges VALUES ('p:anton', 'p:slava', 'KNOWS', '{"status": "active"}');
        INSERT INTO edges VALUES ('p:slava', 'apt:1', 'OWNS', '{"status": "active"}');
        INSERT INTO edges VALUES ('p:slava', 'p:anton', 'KNOWS', '{"status": "active"}');
        INSERT INTO edges VALUES ('p:anton', 'p:bob', 'KNOWS', '{"status": "active"}');
        INSERT INTO edges VALUES ('p:bob', 'p:carol', 'KNOWS', '{"status": "archived"}');
        "#,
    )
    .expect("seed");

    // Forward with cycle prevention
    let c1 = compile("MATCH (a:Person {name: 'Anton'})-[*1..3]->(b:Apartment) RETURN a.name, b.name").unwrap();
    assert!(c1.sql.contains("WITH RECURSIVE"));
    assert!(c1.sql.contains("instr(v.trail"));
    let row: (String, String) = db
        .query_row(&c1.sql, [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!(row, ("Anton".into(), "Istanbul Apt".into()));

    // Target anchor backward
    let c2 = compile("MATCH (a:Person)-[*1..3]->(b:Apartment {name: 'Istanbul Apt'}) RETURN DISTINCT a.name, b.name").unwrap();
    let mut stmt = db.prepare(&c2.sql).unwrap();
    let rows: Vec<String> = stmt
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert_eq!(rows.len(), 2);

    // Incoming direction
    let c3 = compile("MATCH (b:Apartment)<-[*1..3]-(a:Person {name: 'Anton'}) RETURN a.name, b.name").unwrap();
    let row3: (String, String) = db
        .query_row(&c3.sql, [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!(row3, ("Anton".into(), "Istanbul Apt".into()));

    // Unanchored explosion protection
    for bad in [
        "MATCH (a)-[*1..2]->(b) RETURN a, b",
        "MATCH (a)-[*1..2]->(b) RETURN a, b LIMIT 50",
        "MATCH (a:Person)-[*1..2]->(b) RETURN a, b LIMIT 50",
        "MATCH (a:Person)-[*0..3]->(b:Person) RETURN a, b",
        "MATCH (a:Person)-[*3..1]->(b:Person) RETURN a, b",
    ] {
        assert!(compile(bad).is_err(), "expected error for: {}", bad);
    }

    // SQL injection identifiers rejected
    for inj in [
        "MATCH (p:`Person'; DELETE FROM nodes; --`) RETURN count(p)",
        "MATCH (a)-[:`CALLS'; DROP TABLE nodes; --`]->(b) RETURN a",
        "MATCH (p) WHERE p.`name' OR 1=1 --` = 'Alice' RETURN p",
        "MATCH (n) RETURN n; DROP TABLE nodes;",
    ] {
        assert!(compile(inj).is_err(), "expected injection rejected: {}", inj);
    }
}

// --- PostgreSQL dialect (postgres_test.go) ---

#[test]
fn test_postgres_dialect_and_positional_params() {
    let mut params = BTreeMap::new();
    params.insert("status".to_string(), json!("active"));
    params.insert("country".to_string(), json!("PL"));

    let compiled = compile_with_options(
        "
        MATCH (p:Policy)-[:APPLIES_IN]->(j:Jurisdiction)
        WHERE p.status = $status AND (j.code = $country OR p.owner = $status)
        RETURN p.id, p.title
        ",
        params,
        postgres_schema_config(),
    )
    .expect("compile pg");

    assert!(compiled.sql.contains("$1"));
    assert!(compiled.sql.contains("$2"));
    assert!(!compiled.sql.contains("$3"));
    assert_eq!(compiled.param_order, vec!["status", "country"]);
    assert_eq!(compiled.positional_args(), vec![json!("active"), json!("PL")]);

    let vl = compile_with_schema(
        "MATCH (a:Jurisdiction {id: 'jur:krakow'})-[:PART_OF*1..3]->(b:Jurisdiction) RETURN b.id, b.name",
        postgres_schema_config(),
    )
    .expect("compile pg vl");
    assert!(vl.sql.contains("chr(31)"));
    assert!(vl.sql.contains("strpos(v.trail,"));
    assert!(!vl.sql.contains("instr("));
}

// --- Promoted properties (promoted_props_test.go) ---

#[test]
fn test_promoted_props_mixed_mode() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(
        r#"
        CREATE TABLE nodes (
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            rating REAL DEFAULT 0,
            quality TEXT DEFAULT '',
            properties TEXT DEFAULT '{}'
        );
        CREATE TABLE edges (
            from_id TEXT NOT NULL,
            to_id TEXT NOT NULL,
            kind TEXT NOT NULL,
            weight REAL DEFAULT 1,
            properties TEXT DEFAULT '{}'
        );
        INSERT INTO nodes VALUES
            ('m1', 'Media', 8.7, '2160p', '{"title":"Interstellar"}'),
            ('m2', 'Media', 7.4, '1080p', '{"title":"Armageddon"}'),
            ('m3', 'Media', 8.8, '2160p', '{"title":"Inception"}'),
            ('g1', 'Genre', 0, '', '{"name":"Sci-Fi"}');
        INSERT INTO edges VALUES
            ('m1', 'g1', 'HAS_GENRE', 2.0, '{"note":"primary"}'),
            ('m2', 'g1', 'HAS_GENRE', 1.0, '{"note":"secondary"}'),
            ('m3', 'g1', 'HAS_GENRE', 2.0, '{"note":"primary"}');
        "#,
    )
    .unwrap();

    let mut cfg = default_schema_config();
    cfg.node_promoted_props.insert("rating".into(), "rating".into());
    cfg.node_promoted_props.insert("quality".into(), "quality".into());
    cfg.edge_promoted_props.insert("weight".into(), "weight".into());

    let compiled = compile_with_schema(
        "
        MATCH (m:Media)-[r:HAS_GENRE]->(g:Genre)
        WHERE m.rating >= 8.0 AND m.quality = '2160p' AND r.weight >= 2.0
        RETURN m.title AS title, m.rating AS rating, r.weight AS weight, r.note AS note
        ORDER BY m.rating DESC
        ",
        cfg,
    )
    .unwrap();

    assert!(!compiled.sql.contains("json_extract(m.properties, '$.rating')"));
    assert!(!compiled.sql.contains("json_extract(r.properties, '$.weight')"));
    assert!(compiled.sql.contains("json_extract(m.properties, '$.title')"));

    let mut stmt = db.prepare(&compiled.sql).unwrap();
    let rows: Vec<(String, f64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert_eq!(rows, vec![("Inception".into(), 8.8), ("Interstellar".into(), 8.7)]);
}

// --- Ported advanced features (ported_features_test.go + todo_features_test.go) ---

#[test]
fn test_ported_advanced_features() {
    let db = setup_memory_db();
    db.execute_batch(
        r#"
        INSERT INTO nodes VALUES ('org:1', 'Org', '{"name": "Acme"}');
        INSERT INTO nodes VALUES ('p:alice', 'Person', '{"name": "Alice", "age": 30, "role": "eng", "tags": ["go", "sql", "cypher"]}');
        INSERT INTO nodes VALUES ('p:bob', 'Person', '{"name": "Bob", "age": 25, "role": "eng", "tags": ["rust", "go"]}');
        INSERT INTO nodes VALUES ('p:carol', 'Person', '{"name": "Carol", "age": 35, "role": "mgr", "tags": ["python"]}');
        INSERT INTO nodes VALUES ('p:dave', 'Person', '{"name": "Dave", "age": 20, "role": "intern", "tags": []}');

        INSERT INTO edges VALUES ('org:1', 'p:alice', 'HAS_MEMBER', '{}');
        INSERT INTO edges VALUES ('p:dave', 'p:alice', 'KNOWS', '{"weight": 1}');
        INSERT INTO edges VALUES ('p:alice', 'p:bob', 'KNOWS', '{"weight": 5}');
        INSERT INTO edges VALUES ('p:alice', 'p:carol', 'KNOWS', '{"weight": 10}');
        INSERT INTO edges VALUES ('p:bob', 'p:carol', 'KNOWS', '{"weight": 3}');
        "#,
    )
    .unwrap();

    // 1. startNode(r).name / endNode(r).name + list indexing/slicing/head/last/tail
    let c1 = compile("MATCH (a:Person {name: 'Alice'})-[r:KNOWS]->(b:Person {name: 'Bob'}) RETURN startNode(r).name, endNode(r).name, startNode(r).id, endNode(r).id").unwrap();
    let r1: (String, String, String, String) = db
        .query_row(&c1.sql, [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap();
    assert_eq!(r1, ("Alice".into(), "Bob".into(), "p:alice".into(), "p:bob".into()));

    let c2 = compile("MATCH (a:Person {name: 'Alice'}) RETURN a.tags[0], a.tags[-1], a.tags[1..3], head(a.tags), last(a.tags), tail(a.tags), ({x: 'hello'}).x").unwrap();
    let r2: (String, String, String, String, String, String, String) = db
        .query_row(&c2.sql, [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
        })
        .unwrap();
    assert_eq!(r2.0, "go");
    assert_eq!(r2.1, "cypher");
    assert_eq!(r2.2, r#"["sql","cypher"]"#);
    assert_eq!(r2.3, "go");
    assert_eq!(r2.4, "cypher");
    assert_eq!(r2.5, r#"["sql","cypher"]"#);
    assert_eq!(r2.6, "hello");

    // 2. Pattern comprehension
    let c3 = compile("MATCH (a:Person {name: 'Alice'}) RETURN [(a)-[r:KNOWS]->(b:Person) WHERE b.age >= 25 AND r.weight >= 5 | b.name] AS friends").unwrap();
    let friends: String = db.query_row(&c3.sql, [], |r| r.get(0)).unwrap();
    assert!(friends.contains("Bob") && friends.contains("Carol"));

    // 3. Bidirectional anchor expansion without ON 1=1
    let c4 = compile("MATCH (a:Person {name: 'Alice'}) WITH a MATCH (x:Person)-[:KNOWS]->(a)-[:KNOWS]->(y:Person) RETURN x.name, y.name ORDER BY y.name").unwrap();
    assert!(!c4.sql.contains("ON 1=1"));
    let mut stmt = db.prepare(&c4.sql).unwrap();
    let pairs: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert_eq!(pairs, vec![("Dave".into(), "Bob".into()), ("Dave".into(), "Carol".into())]);

    // 4. Multi-stage WITH aggregation pipeline
    let c5 = compile("MATCH (a:Person)-[:KNOWS]->(b:Person) WITH a, count(b) AS deg WITH sum(deg) AS total_edges, count(a) AS active_people RETURN total_edges, active_people").unwrap();
    let (total_edges, active_people): (i64, i64) = db
        .query_row(&c5.sql, [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!((total_edges, active_people), (4, 3));

    // 5. EXISTS { ... } and COUNT { ... } subqueries
    let c6 = compile("MATCH (p:Person) WHERE EXISTS { (p)-[r:KNOWS]->(m:Person) WHERE r.weight >= 5 } RETURN p.name, COUNT { (p)-[:KNOWS]->(m:Person) } AS out_cnt").unwrap();
    let (p_name, out_cnt): (String, i64) = db
        .query_row(&c6.sql, [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!((p_name, out_cnt), ("Alice".into(), 2));

    // 6. Undirected varlen + 1-hop neighbor anchor
    let c7 = compile("MATCH (a:Person {name: 'Bob'})-[:KNOWS*1..2]-(b:Person) WHERE b.name <> 'Bob' RETURN DISTINCT b.name ORDER BY b.name").unwrap();
    let mut stmt = db.prepare(&c7.sql).unwrap();
    let reached: Vec<String> = stmt
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert_eq!(reached, vec!["Alice", "Carol", "Dave"]);

    let c8 = compile("MATCH (o:Org {id: 'org:1'})-[:HAS_MEMBER]->(a:Person)-[:KNOWS*1..2]->(b:Person) RETURN DISTINCT b.name ORDER BY b.name").unwrap();
    let mut stmt = db.prepare(&c8.sql).unwrap();
    let org_reached: Vec<String> = stmt
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert_eq!(org_reached, vec!["Bob", "Carol"]);

    // 7. Standalone RETURN + wildcard LIKE escaping
    let c9 = compile("RETURN 1 + 1 AS res, 'hello' AS msg").unwrap();
    assert!(!c9.sql.contains("FROM"));
    let (res, msg): (i64, String) = db
        .query_row(&c9.sql, [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!((res, msg), (2, "hello".into()));
}

#[test]
fn test_compile_throughput_smoke() {
    let cypher = "
        MATCH (p:Project) WHERE p.name = 'OrdersService'
        OPTIONAL MATCH (p)-[:CONTAINS]->(ep:Endpoint)
        OPTIONAL MATCH (p)-[:USES_DB]->(db:Database)
        RETURN p.name AS project, collect(ep.name) AS eps, collect(db.name) AS dbs, count(ep) AS epCount
    ";
    // Warmup
    for _ in 0..500 {
        std::hint::black_box(compile(cypher).unwrap());
    }
    let iters = 20_000usize;
    let start = std::time::Instant::now();
    for _ in 0..iters {
        let compiled = std::hint::black_box(compile(cypher).unwrap());
        assert!(!compiled.sql.is_empty());
    }
    let elapsed = start.elapsed();
    let per_op_us = elapsed.as_secs_f64() * 1_000_000.0 / iters as f64;
    eprintln!(
        "cypher-sql-rs compile throughput: {} iters in {:?} ({:.2} us/op)",
        iters, elapsed, per_op_us
    );
}

#[test]
fn test_varlen_match_where_anchor_and_pattern_expr_varlen_execution() {
    // 1. MATCH ... WHERE ... anchor detection (MatchClause.where must be inspected even when
    //    allow_unanchored_varlen is false) + SQLite CROSS JOIN in recursive step.
    let sig_b010 = r#"
        MATCH (caller:Function)-[:CALLS*1..2]->(target:Function)
        WHERE coalesce(caller.file_path, caller.path) CONTAINS 'ProjectMapView'
          AND target.name IN ['DomainArchitectureView', 'BaseGraphMap']
          AND NOT coalesce(caller.is_test, false)
        RETURN caller.name AS symbol, target.name AS target
    "#;
    let compiled_b010 = compile(sig_b010).expect(
        "MATCH...WHERE target.name IN [...] must anchor varlen even with allow_unanchored_varlen=false",
    );
    assert!(
        compiled_b010.sql.contains("DomainArchitectureView"),
        "expected target anchor predicate pushed into CTE seed: {}",
        compiled_b010.sql
    );
    assert!(
        compiled_b010.sql.contains("CROSS JOIN edges e"),
        "expected SQLite recursive CTE step to use CROSS JOIN to prevent join reordering: {}",
        compiled_b010.sql
    );

    // 2. Unanchored varlen + variable-length PatternExpression in WHERE (e.g. SIG-P-I-001):
    //    must emit a correlated recursive CTE inside EXISTS(...) and respect min/max hops.
    let cfg = SchemaConfig {
        allow_unanchored_varlen: true,
        ..SchemaConfig::default()
    };

    let sig_i001 = r#"
        MATCH (p1:Package)-[:DEPENDS_ON*1..3]->(p2:Package)
        WHERE (p2)-[:DEPENDS_ON*1..3]->(p1) AND p1.id <> p2.id
        RETURN DISTINCT p1.name AS src, p2.name AS dst
        ORDER BY p1.name, p2.name
    "#;
    let compiled_i001 = compile_with_schema(sig_i001, cfg.clone())
        .expect("unanchored varlen with allow_unanchored_varlen=true must compile");
    assert!(
        compiled_i001.sql.contains("EXISTS (WITH RECURSIVE"),
        "expected PatternExpression varlen to compile to EXISTS (WITH RECURSIVE ...): {}",
        compiled_i001.sql
    );

    // Execute against in-memory SQLite graph with:
    // - 2-node cycle: A -> B -> A
    // - 4-node cycle: C -> D -> E -> F -> C (requires 3-hop return path D->E->F->C!)
    // - 5-node cycle: M -> N -> O -> P -> Q -> M (M->N has 4-hop return path > *1..3)
    // - Acyclic chain: X -> Y -> Z
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch(
        r#"
        CREATE TABLE nodes (id TEXT PRIMARY KEY, kind TEXT NOT NULL, properties TEXT NOT NULL);
        CREATE TABLE edges (from_id TEXT NOT NULL, to_id TEXT NOT NULL, kind TEXT NOT NULL, properties TEXT NOT NULL);
        INSERT INTO nodes VALUES
            ('A','Package','{"name":"A"}'), ('B','Package','{"name":"B"}'),
            ('C','Package','{"name":"C"}'), ('D','Package','{"name":"D"}'),
            ('E','Package','{"name":"E"}'), ('F','Package','{"name":"F"}'),
            ('M','Package','{"name":"M"}'), ('N','Package','{"name":"N"}'),
            ('O','Package','{"name":"O"}'), ('P','Package','{"name":"P"}'),
            ('Q','Package','{"name":"Q"}'),
            ('X','Package','{"name":"X"}'), ('Y','Package','{"name":"Y"}'), ('Z','Package','{"name":"Z"}');
        INSERT INTO edges VALUES
            ('A','B','DEPENDS_ON','{}'), ('B','A','DEPENDS_ON','{}'),
            ('C','D','DEPENDS_ON','{}'), ('D','E','DEPENDS_ON','{}'),
            ('E','F','DEPENDS_ON','{}'), ('F','C','DEPENDS_ON','{}'),
            ('M','N','DEPENDS_ON','{}'), ('N','O','DEPENDS_ON','{}'),
            ('O','P','DEPENDS_ON','{}'), ('P','Q','DEPENDS_ON','{}'), ('Q','M','DEPENDS_ON','{}'),
            ('X','Y','DEPENDS_ON','{}'), ('Y','Z','DEPENDS_ON','{}');
        "#,
    )
    .unwrap();

    let mut stmt = db.prepare(&compiled_i001.sql).unwrap();
    let pairs: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();

    // 2-node cycle matches
    assert!(pairs.contains(&("A".into(), "B".into())));
    assert!(pairs.contains(&("B".into(), "A".into())));
    // 4-node cycle (C->D forward 1 hop, D->E->F->C return 3 hops) MUST match!
    assert!(
        pairs.contains(&("C".into(), "D".into())),
        "4-node cycle (3-hop return path) must be detected; got {:?}",
        pairs
    );
    assert!(pairs.contains(&("C".into(), "F".into())));
    // 5-node cycle: M->N has 4-hop return path (exceeds *1..3), so (M, N) must NOT match,
    // while (M, O) has 2-hop forward + 3-hop return so (M, O) DOES match!
    assert!(
        !pairs.contains(&("M".into(), "N".into())),
        "4-hop return path must respect *1..3 upper bound"
    );
    assert!(pairs.contains(&("M".into(), "O".into())));
    // Acyclic chain must NEVER match
    assert!(!pairs.iter().any(|(s, d)| s == "X" || s == "Y" || s == "Z" || d == "X" || d == "Y" || d == "Z"));

    // 3. Incoming varlen in PatternExpression: WHERE (b)<-[:DEPENDS_ON*2..2]-(a)
    let incoming_q = r#"
        MATCH (a:Package {name: 'X'}), (b:Package)
        WHERE (b)<-[:DEPENDS_ON*2..2]-(a)
        RETURN b.name
    "#;
    let compiled_inc = compile(incoming_q).unwrap();
    let reached: Vec<String> = db
        .prepare(&compiled_inc.sql)
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert_eq!(reached, vec!["Z"]);
}


