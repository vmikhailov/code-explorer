use std::borrow::Cow;

use cypher_sql::{compile_with_schema, default_schema_config, PropertyDefault, SchemaConfig};
use rusqlite::Connection;

fn make_defaults_schema() -> SchemaConfig {
    let mut cfg = default_schema_config();
    cfg.property_defaults
        .insert((None, "is_test".to_owned()), PropertyDefault::Bool(false));
    cfg.property_defaults
        .insert((None, "in_loop".to_owned()), PropertyDefault::Bool(false));
    cfg.property_defaults
        .insert((None, "loop_depth".to_owned()), PropertyDefault::Int(0));
    cfg.property_defaults.insert(
        (Some("Special".to_owned()), "tier".to_owned()),
        PropertyDefault::String(Cow::Borrowed("gold")),
    );
    cfg.property_defaults.insert(
        (None, "tier".to_owned()),
        PropertyDefault::String(Cow::Borrowed("standard")),
    );
    cfg
}

fn seed_sqlite() -> Connection {
    let conn = Connection::open_in_memory().expect("in-memory sqlite");
    conn.execute_batch(
        "CREATE TABLE nodes (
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
         INSERT INTO nodes VALUES
            ('t:prod', 'Type', '{\"name\":\"OrderService\",\"loc\":1200}'),
            ('t:test', 'Type', '{\"name\":\"OrderServiceTests\",\"loc\":1500,\"is_test\":true}'),
            ('t:empty', 'Type', '{\"name\":\"EmptyClass\",\"loc\":10}'),
            ('t:spec', 'Special', '{\"name\":\"Vip\"}'),
            ('f:1', 'Function', '{\"name\":\"Save\"}');
         INSERT INTO edges VALUES
            ('t:prod', 'f:1', 'HAS_METHOD', '{}'),
            ('f:1', 'f:1', 'CALLS', '{\"in_loop\":true,\"loop_depth\":2}'),
            ('t:prod', 't:empty', 'CALLS', '{}');",
    )
    .expect("seed db");
    conn
}

fn query_strings(conn: &Connection, cypher: &str, cfg: &SchemaConfig) -> Vec<String> {
    let compiled = compile_with_schema(cypher, cfg.clone()).expect("compile cypher");
    let mut stmt = conn.prepare(&compiled.sql).expect("prepare sql");
    stmt.query_map([], |row| row.get::<_, String>(0))
        .expect("query")
        .map(|r| r.expect("row"))
        .collect()
}

#[test]
fn omitted_bool_and_int_defaults_work_for_nodes_edges_inline_and_after_with() {
    let cfg = make_defaults_schema();
    let conn = seed_sqlite();

    // 1. NOT t.is_test matches omitted-is_test nodes and excludes is_test=true
    let prod_types = query_strings(
        &conn,
        "MATCH (t:Type) WHERE NOT t.is_test RETURN t.name ORDER BY t.name",
        &cfg,
    );
    assert_eq!(prod_types, vec!["EmptyClass", "OrderService"]);

    // 2. Explicit = false and inline pattern {is_test: false}
    let eq_false = query_strings(
        &conn,
        "MATCH (t:Type) WHERE t.is_test = false RETURN t.name ORDER BY t.name",
        &cfg,
    );
    assert_eq!(eq_false, vec!["EmptyClass", "OrderService"]);

    let inline_false = query_strings(
        &conn,
        "MATCH (t:Type {is_test: false}) RETURN t.name ORDER BY t.name",
        &cfg,
    );
    assert_eq!(inline_false, vec!["EmptyClass", "OrderService"]);

    // 3. Post-WITH CTE preserves defaults on both nodes and edges
    let after_with_node = query_strings(
        &conn,
        "MATCH (t:Type) WITH t WHERE NOT t.is_test RETURN t.name ORDER BY t.name",
        &cfg,
    );
    assert_eq!(after_with_node, vec!["EmptyClass", "OrderService"]);

    let after_with_edge = query_strings(
        &conn,
        "MATCH (a)-[r:CALLS]->(b) WITH a, r WHERE NOT r.in_loop AND r.loop_depth = 0 RETURN a.name",
        &cfg,
    );
    assert_eq!(after_with_edge, vec!["OrderService"]);

    // 4. Positive edge counter & flag check
    let in_loop_callers = query_strings(
        &conn,
        "MATCH (a)-[r:CALLS]->(b) WHERE r.in_loop AND r.loop_depth > 0 RETURN a.name",
        &cfg,
    );
    assert_eq!(in_loop_callers, vec!["Save"]);

    // 5. Label-scoped default overrides unscoped default
    let tiers = query_strings(
        &conn,
        "MATCH (s:Special) RETURN s.tier",
        &cfg,
    );
    assert_eq!(tiers, vec!["gold"]);

    let fallback_tiers = query_strings(
        &conn,
        "MATCH (t:Type) WHERE t.name = 'EmptyClass' RETURN t.tier",
        &cfg,
    );
    assert_eq!(fallback_tiers, vec!["standard"]);
}

#[test]
fn optional_match_unmatched_rows_preserve_null_instead_of_default() {
    let cfg = make_defaults_schema();
    let conn = seed_sqlite();

    let compiled = compile_with_schema(
        "MATCH (t:Type) \
         OPTIONAL MATCH (t)-[:HAS_METHOD]->(m:Function) \
         RETURN t.name, m.is_test \
         ORDER BY t.name",
        cfg,
    )
    .expect("compile optional match");

    let mut stmt = conn.prepare(&compiled.sql).expect("prepare");
    let rows: Vec<(String, Option<i64>)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("query")
        .map(|r| r.expect("row"))
        .collect();

    assert_eq!(
        rows,
        vec![
            ("EmptyClass".to_owned(), None),
            ("OrderService".to_owned(), Some(0)),
            ("OrderServiceTests".to_owned(), None),
        ]
    );
}
