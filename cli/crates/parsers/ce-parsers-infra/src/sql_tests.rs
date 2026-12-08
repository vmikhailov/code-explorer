use super::*;

fn parse_sql(path: &str, src: &str) -> ParsedFile {
    let ctx = ParseContext::new(path, src);
    SqlParser.parse(&ctx).expect("sql parse")
}

#[test]
fn extracts_ddl_triggers_indexes_alter_table_and_view_proc_dml_lineage() {
    let src = r#"
CREATE TABLE users (
id INT PRIMARY KEY,
email VARCHAR(255) NOT NULL
);

CREATE TABLE orders (
id INT PRIMARY KEY,
user_id INT NOT NULL
);

ALTER TABLE orders
ADD CONSTRAINT fk_orders_user FOREIGN KEY (user_id) REFERENCES users(id);

CREATE UNIQUE INDEX idx_users_email ON users (email);

CREATE MATERIALIZED VIEW active_orders AS
SELECT o.id, u.email
FROM orders o
JOIN users u ON u.id = o.user_id;

CREATE OR REPLACE PROCEDURE archive_orders()
AS $$
BEGIN
INSERT INTO archived_orders SELECT * FROM orders;
DELETE FROM orders WHERE id < 100;
END;
$$;

CREATE TRIGGER trg_orders_audit
AFTER INSERT ON orders
FOR EACH ROW
BEGIN
INSERT INTO audit_log (msg) VALUES ('inserted');
END;
"#;
    let pf = parse_sql("db/schema.sql", src);

    let ds_id = ids::sql_file_dataset_id("db/schema.sql", "dbo");
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::DataSet && n.id == ds_id));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Table && n.name == "users"));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Table && n.name == "orders"));
    assert!(pf.nodes.iter().any(|n| {
        n.kind == NodeKind::Table
            && n.name == "active_orders"
            && n.prop("table_type") == Some(&json!("materialized_view"))
    }));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Procedure && n.name == "archive_orders"));
    assert!(pf.nodes.iter().any(|n| {
        n.kind == NodeKind::Procedure
            && n.name == "trg_orders_audit"
            && n.prop("routine_kind") == Some(&json!("trigger"))
    }));
    let orders_id = ids::sql_file_table_id(&ds_id, "orders");
    let active_orders_id = ids::sql_file_table_id(&ds_id, "active_orders");
    let proc_id = ids::sql_file_procedure_id(&ds_id, "archive_orders");
    let trig_id = ids::sql_file_procedure_id(&ds_id, "trg_orders_audit");

    // ALTER TABLE foreign key REFERENCES -> UnresolvedRef(DependsOn)
    assert!(pf.unresolved_refs.iter().any(|r| {
        r.kind == RelationshipKind::DependsOn
            && r.from_id == orders_id
            && r.target_name == "users"
    }));
    // View reads from orders & users
    assert!(pf.unresolved_refs.iter().any(|r| {
        r.kind == RelationshipKind::ReadsFrom
            && r.from_id == active_orders_id
            && r.target_name == "orders"
    }));
    // Procedure writes to archived_orders and emits inner Query nodes
    assert!(pf.unresolved_refs.iter().any(|r| {
        r.kind == RelationshipKind::WritesTo
            && r.from_id == proc_id
            && r.target_name == "archived_orders"
    }));
    assert!(pf.unresolved_refs.iter().any(|r| {
        r.kind == RelationshipKind::WritesTo
            && r.from_id == trig_id
            && r.target_name == "audit_log"
    }));
    assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Query && n.name == "SELECT Query #1"));
}
