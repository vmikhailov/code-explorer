//! Comprehensive multi-dialect SQL extraction, tokenizer, DDL lineage, CTE filtering,
//! dbt Jinja, and stored-procedure tests for `ce_semantics::sql`.

use ce_ontology::RelationshipKind;
use ce_semantics::sql::{
    classify_sql_query_name, extract_sql_called_procedures, extract_sql_ddl_relations,
    extract_sql_table_ops, extract_sql_table_ops_nested, format_sql_query_name, infer_sql_dialect,
    looks_like_sql, tokenize_sql,
};

fn ops_summary(sql: &str) -> Vec<(String, RelationshipKind)> {
    extract_sql_table_ops(sql)
        .into_iter()
        .map(|o| (o.table_name, o.rel_kind))
        .collect()
}

fn ops_with_schema(sql: &str) -> Vec<(Option<String>, String, bool)> {
    extract_sql_table_ops(sql)
        .into_iter()
        .map(|o| (o.schema, o.table_name, o.is_write))
        .collect()
}

// ===========================================================================
// 1. DML: SELECT / JOIN / INSERT / UPDATE / DELETE / MERGE / TRUNCATE / COPY
// ===========================================================================

#[test]
fn select_with_multiple_join_kinds_and_aliases() {
    let sql = r#"
        SELECT o.id, c.email, p.sku, s.carrier
        FROM orders AS o
        INNER JOIN customers c ON c.id = o.customer_id
        LEFT OUTER JOIN order_items oi ON oi.order_id = o.id
        RIGHT JOIN products p ON p.id = oi.product_id
        CROSS JOIN shipments s
        WHERE o.status = 'paid'
    "#;
    let ops = ops_summary(sql);
    for tbl in ["orders", "customers", "order_items", "products", "shipments"] {
        assert!(
            ops.contains(&(tbl.to_owned(), RelationshipKind::ReadsFrom)),
            "missing read on {tbl}; got {ops:?}"
        );
    }
    assert!(
        !ops.iter().any(|(_, rel)| *rel == RelationshipKind::WritesTo),
        "SELECT must never emit WritesTo; got {ops:?}"
    );
}

#[test]
fn select_with_comma_join_and_subqueries() {
    let sql = r#"
        SELECT u.id
        FROM users u, memberships m
        WHERE u.id = m.user_id
          AND u.org_id IN (SELECT org_id FROM active_orgs WHERE tier = 'pro')
          AND EXISTS (SELECT 1 FROM entitlements e WHERE e.user_id = u.id)
    "#;
    let ops = ops_summary(sql);
    for tbl in ["users", "memberships", "active_orgs", "entitlements"] {
        assert!(
            ops.contains(&(tbl.to_owned(), RelationshipKind::ReadsFrom)),
            "missing read on {tbl}; got {ops:?}"
        );
    }
}

#[test]
fn select_union_all_and_intersect_extracts_all_branches() {
    let sql = r#"
        SELECT id FROM eu_orders
        UNION ALL
        SELECT id FROM us_orders
        EXCEPT
        SELECT id FROM cancelled_orders
    "#;
    let ops = ops_summary(sql);
    for tbl in ["eu_orders", "us_orders", "cancelled_orders"] {
        assert!(
            ops.contains(&(tbl.to_owned(), RelationshipKind::ReadsFrom)),
            "missing read on {tbl}; got {ops:?}"
        );
    }
}

#[test]
fn insert_into_select_emits_write_and_read() {
    let sql = r#"
        INSERT INTO billing_archive (order_id, amount)
        SELECT id, total FROM orders WHERE created_at < '2025-01-01'
    "#;
    let ops = ops_summary(sql);
    assert!(ops.contains(&("billing_archive".to_owned(), RelationshipKind::WritesTo)));
    assert!(ops.contains(&("orders".to_owned(), RelationshipKind::ReadsFrom)));
}

#[test]
fn update_with_from_and_join_emits_target_write_and_source_reads() {
    let sql = r#"
        UPDATE accounts
        SET balance = accounts.balance + tx.delta
        FROM pending_ledger tx
        JOIN exchange_rates fx ON fx.currency = tx.currency
        WHERE accounts.id = tx.account_id
    "#;
    let ops = ops_summary(sql);
    assert!(ops.contains(&("accounts".to_owned(), RelationshipKind::WritesTo)));
    assert!(ops.contains(&("pending_ledger".to_owned(), RelationshipKind::ReadsFrom)));
    assert!(ops.contains(&("exchange_rates".to_owned(), RelationshipKind::ReadsFrom)));
}

#[test]
fn delete_from_emits_only_writes_to_not_reads_from() {
    let sql = "DELETE FROM expired_sessions WHERE expires_at < NOW()";
    let ops = ops_summary(sql);
    assert_eq!(ops, vec![("expired_sessions".to_owned(), RelationshipKind::WritesTo)]);
}

#[test]
fn delete_from_using_emits_target_write_and_using_read() {
    let sql = "DELETE FROM sessions USING revoked_tokens WHERE sessions.token_id = revoked_tokens.id";
    let ops = ops_summary(sql);
    assert!(ops.contains(&("sessions".to_owned(), RelationshipKind::WritesTo)));
    assert!(ops.contains(&("revoked_tokens".to_owned(), RelationshipKind::ReadsFrom)));
}

#[test]
fn merge_into_using_emits_target_write_and_source_read() {
    let sql = r#"
        MERGE INTO inventory AS dst
        USING incoming_stock AS src
        ON dst.sku = src.sku
        WHEN MATCHED THEN UPDATE SET qty = dst.qty + src.qty
        WHEN NOT MATCHED THEN INSERT (sku, qty) VALUES (src.sku, src.qty)
    "#;
    let ops = ops_summary(sql);
    assert!(ops.contains(&("inventory".to_owned(), RelationshipKind::WritesTo)));
    assert!(ops.contains(&("incoming_stock".to_owned(), RelationshipKind::ReadsFrom)));
}

#[test]
fn truncate_and_replace_into_emit_writes_to_and_filter_temp_tables() {
    let trunc = ops_summary("TRUNCATE TABLE staging_events");
    assert!(trunc.contains(&("staging_events".to_owned(), RelationshipKind::WritesTo)));

    // `temp_*` table names are filtered as temporary scratch tables.
    let trunc_temp = ops_summary("TRUNCATE TABLE temp_staging");
    assert!(trunc_temp.is_empty(), "temp_staging should be filtered; got {trunc_temp:?}");

    let repl = ops_summary("REPLACE INTO feature_flags (key, enabled) VALUES ('v2', 1)");
    assert!(repl.contains(&("feature_flags".to_owned(), RelationshipKind::WritesTo)));
}

// ===========================================================================
// 2. CTE Filtering (Single, Multiple, Recursive, Nested)
// ===========================================================================

#[test]
fn cte_names_are_filtered_out_while_underlying_tables_remain() {
    let sql = r#"
        WITH recent_orders AS (
            SELECT id, user_id FROM orders WHERE created_at > '2026-01-01'
        ),
        vip_users AS (
            SELECT id FROM users WHERE tier = 'vip'
        )
        SELECT ro.id
        FROM recent_orders ro
        JOIN vip_users vu ON vu.id = ro.user_id
        JOIN payments p ON p.order_id = ro.id
    "#;
    let ops = ops_summary(sql);
    let names: Vec<&str> = ops.iter().map(|(n, _)| n.as_str()).collect();
    assert!(!names.contains(&"recent_orders"), "CTE recent_orders leaked: {names:?}");
    assert!(!names.contains(&"vip_users"), "CTE vip_users leaked: {names:?}");
    for real in ["orders", "users", "payments"] {
        assert!(names.contains(&real), "missing real table {real}: {names:?}");
    }
}

#[test]
fn recursive_cte_does_not_leak_and_keeps_base_table() {
    let sql = r#"
        WITH RECURSIVE org_tree AS (
            SELECT id, parent_id FROM departments WHERE parent_id IS NULL
            UNION ALL
            SELECT d.id, d.parent_id FROM departments d JOIN org_tree t ON d.parent_id = t.id
        )
        SELECT * FROM org_tree
    "#;
    let ops = ops_summary(sql);
    let names: Vec<&str> = ops.iter().map(|(n, _)| n.as_str()).collect();
    assert!(!names.contains(&"org_tree"), "recursive CTE leaked: {names:?}");
    assert!(names.contains(&"departments"), "missing departments: {names:?}");
}

// ===========================================================================
// 3. Quoting, Schema Qualification & Multi-Dialect Identifiers
// ===========================================================================

#[test]
fn preserves_schema_across_tsql_postgres_mysql_and_snowflake() {
    let tsql = ops_with_schema("SELECT * FROM [sales].[OrderLines] WITH (NOLOCK)");
    assert!(
        tsql.iter()
            .any(|(s, t, w)| s.as_deref() == Some("sales") && t == "OrderLines" && !w),
        "got {tsql:?}"
    );

    let pg = ops_with_schema(r#"INSERT INTO "billing"."invoices" ("id") VALUES (1)"#);
    assert!(
        pg.iter()
            .any(|(s, t, w)| s.as_deref() == Some("billing") && t == "invoices" && *w),
        "got {pg:?}"
    );

    let mysql = ops_with_schema("UPDATE `shop`.`inventory` SET qty = 5 WHERE id = 1");
    assert!(
        mysql
            .iter()
            .any(|(s, t, w)| s.as_deref() == Some("shop") && t == "inventory" && *w),
        "got {mysql:?}"
    );

    let snow = ops_with_schema("SELECT * FROM PROD_DB.ANALYTICS.DAILY_EVENTS");
    assert!(
        snow.iter()
            .any(|(s, t, w)| s.as_deref() == Some("ANALYTICS") && t == "DAILY_EVENTS" && !w),
        "got {snow:?}"
    );
}

#[test]
fn handles_only_lateral_and_if_not_exists_modifiers() {
    let pg_only = ops_summary("SELECT * FROM ONLY public.parent_events");
    assert!(pg_only.contains(&("parent_events".to_owned(), RelationshipKind::ReadsFrom)));

    let ddl = ops_summary("CREATE TABLE IF NOT EXISTS audit_events (id INT)");
    assert!(ddl.contains(&("audit_events".to_owned(), RelationshipKind::Defines)));
}

#[test]
fn handles_template_schema_prefixes_and_printf_specifiers() {
    let tpl = ops_summary("SELECT * FROM {SCHEMA}.user_profiles JOIN %s.roles ON 1=1");
    assert!(
        tpl.iter().any(|(t, _)| t == "user_profiles"),
        "expected user_profiles; got {tpl:?}"
    );
    assert!(
        tpl.iter().any(|(t, _)| t == "roles"),
        "expected roles; got {tpl:?}"
    );
}

// ===========================================================================
// 4. Comments, Escaped Quotes & String-Literal Isolation
// ===========================================================================

#[test]
fn ignores_tables_inside_line_and_block_comments_and_strings() {
    let sql = r#"
        -- SELECT * FROM fake_line_comment_table
        /* JOIN fake_block_comment_table */
        SELECT 'SELECT * FROM fake_string_table' AS note,
               'O''Brien FROM fake_escaped_quote' AS author
        FROM /* inline comment */ real_articles
    "#;
    let ops = ops_summary(sql);
    assert_eq!(ops, vec![("real_articles".to_owned(), RelationshipKind::ReadsFrom)]);
}

#[test]
fn extract_nested_sql_handles_cte_and_subqueries() {
    let sql = r#"
        WITH cte AS (SELECT id FROM base_a)
        SELECT * FROM cte JOIN (SELECT id FROM base_b) sub ON cte.id = sub.id
    "#;
    let ops = extract_sql_table_ops_nested(sql);
    let names: Vec<&str> = ops.iter().map(|o| o.table_name.as_str()).collect();
    assert!(!names.contains(&"cte"), "CTE must not leak in nested extract: {names:?}");
    assert!(names.contains(&"base_a"));
    assert!(names.contains(&"base_b"));
}

// ===========================================================================
// 5. DDL Lineage: Foreign Keys, Views, CTAS, Triggers, Procedures
// ===========================================================================

#[test]
fn ddl_foreign_keys_in_create_and_alter_table() {
    let sql = r#"
        CREATE TABLE sales.order_items (
            id INT PRIMARY KEY,
            order_id INT REFERENCES sales.orders(id),
            product_id INT REFERENCES catalog.products(id)
        );
        ALTER TABLE sales.order_items
            ADD CONSTRAINT fk_warehouse FOREIGN KEY (warehouse_id)
            REFERENCES logistics.warehouses(id);
    "#;
    let rels = extract_sql_ddl_relations(sql);
    assert!(
        rels.fk_references.iter().any(|(src, dst)| {
            src.1 == "order_items" && dst.1 == "orders" && dst.0.as_deref() == Some("sales")
        }),
        "missing FK order_items -> orders; got {:?}",
        rels.fk_references
    );
    assert!(
        rels.fk_references
            .iter()
            .any(|(src, dst)| src.1 == "order_items" && dst.1 == "products"),
        "missing FK order_items -> products; got {:?}",
        rels.fk_references
    );
    assert!(
        rels.fk_references
            .iter()
            .any(|(src, dst)| src.1 == "order_items" && dst.1 == "warehouses"),
        "missing ALTER FK order_items -> warehouses; got {:?}",
        rels.fk_references
    );
}

#[test]
fn ddl_view_materialized_view_and_ctas_lineage() {
    let sql = r#"
        CREATE OR REPLACE VIEW analytics.active_customers AS
            SELECT c.id, o.total FROM crm.customers c JOIN billing.orders o ON o.cid = c.id;
        CREATE MATERIALIZED VIEW analytics.daily_revenue AS
            SELECT * FROM billing.invoices;
        CREATE TABLE analytics.order_snapshot AS
            SELECT * FROM billing.orders;
    "#;
    let rels = extract_sql_ddl_relations(sql);
    assert!(
        rels.view_reads
            .iter()
            .any(|(v, s)| v.1 == "active_customers" && s.1 == "customers"),
        "got {:?}",
        rels.view_reads
    );
    assert!(
        rels.view_reads
            .iter()
            .any(|(v, s)| v.1 == "active_customers" && s.1 == "orders"),
        "got {:?}",
        rels.view_reads
    );
    assert!(
        rels.view_reads
            .iter()
            .any(|(v, s)| v.1 == "daily_revenue" && s.1 == "invoices"),
        "got {:?}",
        rels.view_reads
    );
    assert!(
        rels.view_reads
            .iter()
            .any(|(v, s)| v.1 == "order_snapshot" && s.1 == "orders"),
        "got {:?}",
        rels.view_reads
    );
}

#[test]
fn ddl_skips_temporary_tables_and_extracts_triggers() {
    let sql = r#"
        CREATE TEMP TABLE scratch_work AS SELECT * FROM raw_events;
        CREATE TRIGGER trg_orders_audit
        AFTER INSERT ON orders
        FOR EACH ROW
        EXECUTE FUNCTION fn_write_order_audit();
    "#;
    let rels = extract_sql_ddl_relations(sql);
    assert!(
        !rels.view_reads.iter().any(|(v, _)| v.1 == "scratch_work"),
        "TEMP table should be skipped; got {:?}",
        rels.view_reads
    );
    assert!(
        rels.trigger_names.iter().any(|t| t == "trg_orders_audit"),
        "missing trigger name; got {:?}",
        rels.trigger_names
    );
    assert!(
        rels.table_triggers
            .iter()
            .any(|((_, tbl), proc_name)| tbl == "orders" && proc_name == "fn_write_order_audit"),
        "missing table trigger binding; got {:?}",
        rels.table_triggers
    );
}

#[test]
fn ddl_procedure_handles_begin_transaction_end_loop_end_while_and_proc_calls() {
    let sql = r#"
        CREATE PROCEDURE nightly_reconcile()
        BEGIN
            BEGIN TRANSACTION;
            WHILE has_more = 1 DO
                SELECT * FROM raw_settlements;
            END WHILE;
            LOOP
                UPDATE accounts SET synced = 1;
            END LOOP;
            CALL notify_finance();
            INSERT INTO reconcile_runs (ok) VALUES (1);
        END;
    "#;
    let rels = extract_sql_ddl_relations(sql);
    let tables: Vec<(&str, RelationshipKind)> = rels
        .proc_table_ops
        .iter()
        .map(|(_, _, t, rel)| (t.as_str(), *rel))
        .collect();
    assert!(
        tables.contains(&("raw_settlements", RelationshipKind::ReadsFrom)),
        "got {tables:?}"
    );
    assert!(
        tables.contains(&("accounts", RelationshipKind::WritesTo)),
        "got {tables:?}"
    );
    assert!(
        tables.contains(&("reconcile_runs", RelationshipKind::WritesTo)),
        "got {tables:?}"
    );
    assert!(
        rels.proc_calls
            .iter()
            .any(|(caller, callee)| caller == "nightly_reconcile" && callee == "notify_finance"),
        "missing proc call; got {:?}",
        rels.proc_calls
    );
}

// ===========================================================================
// 6. dbt Jinja, Stored Procedures, Helpers & Dialect Detection
// ===========================================================================

#[test]
fn dbt_jinja_ref_and_source_extract_tables_and_skip_comments() {
    let sql = r#"
        {# {{ ref('ignored_model') }} {{ source('ignored', 'tbl') }} #}
        SELECT a.id, b.amount
        FROM {{ ref('stg_customers') }} a
        JOIN {{ ref('finance', 'stg_payments') }} b ON b.cid = a.id
        JOIN {{ source('raw_stripe', 'charges') }} c ON c.id = b.charge_id
    "#;
    let ops = ops_summary(sql);
    let names: Vec<&str> = ops.iter().map(|(n, _)| n.as_str()).collect();
    assert!(!names.contains(&"ignored_model"));
    assert!(!names.contains(&"tbl"));
    for expected in ["stg_customers", "stg_payments", "charges"] {
        assert!(names.contains(&expected), "missing dbt table {expected}; got {names:?}");
    }
}

#[test]
fn extracts_called_procedures_for_exec_and_call() {
    let procs = extract_sql_called_procedures(
        "EXEC dbo.sp_recalc_totals @orderId = 42; CALL billing.recompute_tax(42);",
    );
    assert!(procs.iter().any(|p| p.ends_with("sp_recalc_totals")), "got {procs:?}");
    assert!(procs.iter().any(|p| p.ends_with("recompute_tax")), "got {procs:?}");
}

#[test]
fn looks_like_sql_and_query_classification_and_dialect_inference() {
    assert!(looks_like_sql("SELECT id FROM users WHERE active = 1"));
    assert!(looks_like_sql("INSERT INTO logs (msg) VALUES ('ok')"));
    assert!(looks_like_sql("UPDATE users SET name = 'a' WHERE id = 1"));
    assert!(looks_like_sql("DELETE FROM sessions WHERE id = 1"));
    assert!(!looks_like_sql("Select an option from the dropdown menu"));
    assert!(!looks_like_sql("Update your profile settings"));
    assert!(!looks_like_sql("hello world"));

    assert_eq!(classify_sql_query_name("SELECT * FROM users"), "SELECT Query");
    assert_eq!(classify_sql_query_name("INSERT INTO users VALUES (1)"), "INSERT Query");
    assert_eq!(classify_sql_query_name("UPDATE users SET a = 1"), "UPDATE Query");
    assert_eq!(classify_sql_query_name("DELETE FROM users"), "DELETE Query");
    assert_eq!(classify_sql_query_name("MERGE INTO a USING b ON a.id = b.id"), "MERGE Query");

    let formatted = format_sql_query_name("\"SELECT id FROM users\"");
    assert_eq!(formatted, "SELECT Query: SELECT id FROM users");

    assert_eq!(
        infer_sql_dialect("SELECT SAFE_DIVIDE(a, b) FROM `proj.analytics.events`"),
        Some("BigQuery")
    );
    assert_eq!(
        infer_sql_dialect("CREATE TABLE metrics (ts DateTime) ENGINE = MergeTree() ORDER BY ts"),
        Some("ClickHouse")
    );
    assert_eq!(infer_sql_dialect("SELECT id FROM users"), None);
}

#[test]
fn tokenizer_handles_unterminated_strings_comments_and_unicode_without_panicking() {
    let nasty_inputs = [
        "",
        "   \t\n  ",
        "SELECT 'unterminated string with юникод",
        "SELECT /* unterminated block comment",
        "SELECT \"unterminated ident",
        "SELECT [unterminated bracket",
        "SELECT `unterminated backtick",
        "SELECT * FROM таблицы WHERE имя = 'привет'",
    ];
    for input in nasty_inputs {
        let _ = tokenize_sql(input);
        let _ = extract_sql_table_ops(input);
        let _ = extract_sql_ddl_relations(input);
    }
}

#[test]
fn looks_like_sql_rejects_natural_language_exec_and_truncated_scalar_fragments() {
    assert!(!looks_like_sql("Execute Read-Only OpenCypher Query"));
    assert!(!looks_like_sql("Call customer support team today"));
    assert!(!looks_like_sql("SELECT COUNT("));
    assert!(!looks_like_sql("SELECT (1 + 2"));

    assert!(looks_like_sql("EXEC dbo.sp_recalc_totals @orderId = 42"));
    assert!(looks_like_sql("CALL billing.recompute_tax(42)"));
    assert!(looks_like_sql("CALL notify_finance()"));
    assert!(looks_like_sql("SELECT COUNT(1)"));
    assert!(looks_like_sql("SELECT NOW()"));
}
