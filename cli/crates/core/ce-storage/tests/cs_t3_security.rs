//! Tier-3 Cypher security validator tests ported from
//! `CodeExplorer.Cypher.Tests/CypherSecurityValidatorTests.cs` (30 test attributes).

use std::collections::BTreeMap;

use ce_storage::security::{validate_read_only_cypher, validate_read_only_sql};
use ce_storage::{GraphStore, StorageError};

#[test]
fn validate_read_only_valid_read_queries_with_substrings_does_not_throw() {
    let valid_queries = [
        "MATCH (d:Database) RETURN d.type AS databaseType",
        "MATCH (n:File) RETURN n.offset AS offset",
        "MATCH (n) WHERE n.name = 'Preset' RETURN n",
        "MATCH (n) WHERE n.action = 'SET' RETURN n",
        "MATCH (n) WHERE n.status = 'DELETED' RETURN n",
        "// Please set up the database\nMATCH (n) RETURN n",
        "/* multi-line create comment */ MATCH (n) RETURN n",
        "MATCH (n) RETURN n.set",
        "MATCH (n) RETURN n.`set`",
        "MATCH (n:Set) RETURN n",
        "MATCH (p:Project)-[:DEPENDS_ON]->(dep:Project) RETURN p.name, dep.name",
        "MATCH (n) WHERE n.id IN ['workspace:entry:afisha:Vitest:Suite:Eli\\'s Pub calendar page', 'workspace:entry:afisha:Vitest:Suite:hall''s own title'] RETURN n",
        "MATCH (n) WHERE n.query = 'SELECT \n FROM table \n WHERE action = \\'SET\\'' RETURN n",
        "MATCH (n) WHERE n.description = \"Line 1 \n SET n.val = 1 \n Line 2\" RETURN n",
        "MATCH (n) WHERE n.name = 'bullmq:set' RETURN n",
        "MATCH (src)-[r]->(tgt) WHERE src.id IN ['bullmq:set', 'bullmq:merge'] RETURN src.id",
    ];

    for query in valid_queries {
        assert!(
            validate_read_only_cypher(query).is_ok(),
            "expected valid read-only query to pass security validation: {query}"
        );
    }
}

#[test]
fn validate_read_only_mutating_queries_throws_security_violation() {
    let mutating_queries = [
        "MATCH (n) SET n.name = 'test'",
        "MATCH (n) sEt n.name = 'test'",
        "SET n.name = 'test'",
        "CREATE (n:Node {name: 'foo'})",
        "cReAtE (n:Node)",
        "MATCH (n) DETACH DELETE n",
        "MATCH (n) DELETE n",
        "MERGE (n:Node {id: 1})",
        "MATCH (n) REMOVE n.prop",
        "DROP INDEX test_idx",
        "ALTER TABLE users",
        "TRUNCATE TABLE logs",
    ];

    let store = GraphStore::open_in_memory().expect("open_in_memory");
    let empty = BTreeMap::new();

    for query in mutating_queries {
        let err = validate_read_only_cypher(query).expect_err(&format!(
            "expected mutating query to fail security validation: {query}"
        ));
        assert!(
            matches!(err, StorageError::ReadOnlyViolation(_)),
            "expected ReadOnlyViolation for '{query}', got: {err:?}"
        );

        let store_err = store
            .execute_cypher(query, &empty)
            .expect_err(&format!("expected GraphStore::execute_cypher to reject '{query}'"));
        assert!(
            matches!(store_err, StorageError::ReadOnlyViolation(_)),
            "expected GraphStore ReadOnlyViolation for '{query}', got: {store_err:?}"
        );
    }
}

#[test]
fn validate_read_only_sql_rejects_backslash_quote_bypass() {
    // In SQLite, `\'` does NOT escape a single quote; `'a\'` closes the string literal.
    let err = validate_read_only_sql("SELECT 'a\\'; DROP TABLE nodes; --'")
        .expect_err("SQL validator must reject backslash-before-quote DROP injection");
    assert!(matches!(err, StorageError::ReadOnlyViolation(_)));

    // Doubled single quotes remain valid inside SQL string literals.
    assert!(validate_read_only_sql("SELECT 'it''s DROP safe' FROM nodes").is_ok());
}
