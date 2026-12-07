use super::*;

#[test]
fn rewrites_single_and_multi_edge_kinds() {
    let sql = "SELECT a.name, b.name FROM nodes a JOIN edges _r0 ON _r0.from_id = a.nid AND _r0.kind = 'CALLS' JOIN nodes b ON b.nid = _r0.to_id";
    let rewritten = rewrite_edge_kind_literals(sql);
    let calls_id = RelationshipKind::Calls.id();
    assert!(rewritten.contains(&format!("_r0.kind = {calls_id}")));
    assert!(!rewritten.contains("'CALLS'"));
}

#[test]
fn rewrites_in_list_and_preserves_non_edge_aliases() {
    let sql = "SELECT a.name FROM nodes a JOIN edges e ON e.from_id = a.nid AND e.kind IN ('CALLS', 'DEPENDS_ON') WHERE a.name = 'CALLS'";
    let rewritten = rewrite_edge_kind_literals(sql);
    let calls_id = RelationshipKind::Calls.id();
    let deps_id = RelationshipKind::DependsOn.id();
    assert!(rewritten.contains(&format!("e.kind IN ({calls_id}, {deps_id})")));
    assert!(rewritten.contains("a.name = 'CALLS'"));
}
