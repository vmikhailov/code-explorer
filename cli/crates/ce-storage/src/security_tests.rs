use super::*;

#[test]
fn allows_read_only_cypher_with_keywords_in_strings_and_props() {
    assert!(validate_read_only_cypher(
        "MATCH (n:Type) WHERE n.name = 'CREATE DELETE SET' AND n.set = 1 RETURN n.id"
    )
    .is_ok());
    assert!(validate_read_only_cypher(
        "// CREATE (x)\nMATCH (n:Function)-[:CALLS]->(m) RETURN n.name, m.name LIMIT 10"
    )
    .is_ok());
}

#[test]
fn rejects_mutating_cypher() {
    assert!(validate_read_only_cypher("CREATE (n:Type {name: 'X'})").is_err());
    assert!(validate_read_only_cypher("MATCH (n) DETACH DELETE n").is_err());
    assert!(validate_read_only_cypher("MATCH (n) SET n.name = 'foo'").is_err());
    assert!(validate_read_only_cypher("MERGE (n:Type {id: '1'})").is_err());
}

#[test]
fn rejects_mutating_sql() {
    assert!(validate_read_only_sql("SELECT * FROM nodes LIMIT 5").is_ok());
    assert!(validate_read_only_sql("DELETE FROM nodes").is_err());
    assert!(validate_read_only_sql("DROP TABLE nodes").is_err());
    assert!(validate_read_only_sql("UPDATE nodes SET name = 'x'").is_err());
}
