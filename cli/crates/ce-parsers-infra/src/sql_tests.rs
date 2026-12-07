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
    assert!(pf.nodes.iter().any(|n| {
        n.kind == NodeKind::Member
            && n.name == "idx_users_email"
            && n.prop("member_kind") == Some(&json!("index"))
    }));
    // ALTER TABLE foreign key REFERENCES -> DependsOn
    assert!(pf.edges.iter().any(|e| {
        e.kind == RelationshipKind::DependsOn
            && e.from_id == ids::table_id("orders")
            && e.to_id == ids::table_id("users")
    }));
    // View reads from orders & users
    assert!(pf.edges.iter().any(|e| {
        e.kind == RelationshipKind::ReadsFrom
            && e.from_id == ids::table_id("active_orders")
            && e.to_id == ids::table_id("orders")
    }));
    // Procedure writes to archived_orders and reads/writes orders
    let proc_id = ids::symbol_id("db/schema.sql", NodeKind::Procedure, "archive_orders");
    assert!(pf.edges.iter().any(|e| {
        e.kind == RelationshipKind::WritesTo
            && e.from_id == proc_id
            && e.to_id == ids::table_id("archived_orders")
    }));
    // Trigger triggers edge and writes to audit_log
    let trig_id = ids::symbol_id("db/schema.sql", NodeKind::Procedure, "trg_orders_audit");
    assert!(pf.edges.iter().any(|e| {
        e.kind == RelationshipKind::Triggers
            && e.from_id == ids::table_id("orders")
            && e.to_id == trig_id
    }));
    assert!(pf.edges.iter().any(|e| {
        e.kind == RelationshipKind::WritesTo
            && e.from_id == trig_id
            && e.to_id == ids::table_id("audit_log")
    }));
}
