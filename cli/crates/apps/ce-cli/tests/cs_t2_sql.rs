//! Tier-2 SQL dialect, false-positive, and schema/procedure tests ported from:
//! - `SqlDialectParserTests.cs` (11)
//! - `SqlParserFalsePositiveTests.cs` (9)
//! - `SqlDataSchemaAndProceduresTests.cs` (2; `SampleProjects_SqlMigrations` skipped because already covered in `sample_projects_groundtruth.rs`)

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;

use ce_analysis::AnalysisService;
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::{DiagramFormat, DiagramType, RelationshipKind};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_semantics::sql::{
    SqlTableOp, extract_sql_ddl_relations, extract_sql_table_ops, extract_sql_table_ops_nested,
};
use ce_storage::GraphStore;

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&DotnetPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    SharedEnv { parsers, semantics }
});

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let base = std::env::temp_dir().join(format!(
            "ce2_cs_t2_sql_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).expect("create temp ws");
        let db = base.join(".ce_test_graph.db");
        Self { root: base, db }
    }

    fn write(&self, rel: &str, content: &str) {
        let full = self.root.join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        std::fs::write(full, content).expect("write fixture file");
    }

    fn scan(&self) -> GraphStore {
        let env = &*ENV;
        let mut opts = IndexOptions::new(&self.root, &self.db);
        opts.clear = true;
        IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .unwrap_or_else(|e| panic!("scan failed for {}: {e}", self.root.display()));
        GraphStore::open_read_only(&self.db).expect("open db")
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn str_cell(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn query_pairs(store: &GraphStore, cypher: &str) -> Vec<(String, String)> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1])))
        .collect()
}

fn canonical_name(op: &SqlTableOp) -> String {
    match (&op.database, &op.schema) {
        (Some(db), Some(sch)) => format!("{db}.{sch}.{}", op.table_name),
        (None, Some(sch)) => format!("{sch}.{}", op.table_name),
        _ => op.table_name.clone(),
    }
}

fn table_names(sql: &str) -> Vec<String> {
    extract_sql_table_ops(sql)
        .iter()
        .map(canonical_name)
        .collect()
}

fn nested_table_names(sql: &str) -> Vec<String> {
    extract_sql_table_ops_nested(sql)
        .iter()
        .map(|op| op.table_name.clone())
        .collect()
}

// ============================================================================
// SqlDialectParserTests.cs (11)
// ============================================================================

#[test]
fn ansi_select_with_joins_extracts_tables_correctly() {
    let sql = r#"
SELECT u.id, o.total
FROM users u
INNER JOIN orders o ON u.id = o.user_id
LEFT JOIN shipping_addresses a ON u.id = a.user_id
WHERE u.status = 'ACTIVE';
"#;
    let tables = table_names(sql);
    assert!(tables.iter().any(|t| t == "users"), "got {tables:?}");
    assert!(tables.iter().any(|t| t == "orders"), "got {tables:?}");
    assert!(
        tables.iter().any(|t| t == "shipping_addresses"),
        "got {tables:?}"
    );
    assert!(!tables.iter().any(|t| t == "ACTIVE"));
    assert!(!tables.iter().any(|t| t == "u"));
    assert!(!tables.iter().any(|t| t == "o"));
}

#[test]
fn cte_names_are_isolated_and_never_extracted_as_tables() {
    let sql = r#"
WITH RECURSIVE del_rec(id) AS (
    SELECT id FROM deleted_items
    UNION ALL
    SELECT c.id FROM items c JOIN del_rec d ON c.parent_id = d.id
),
summary_cte AS (
    SELECT * FROM metrics_log
)
SELECT * FROM del_rec
JOIN summary_cte ON del_rec.id = summary_cte.id;
"#;
    let tables = table_names(sql);
    assert!(
        !tables.iter().any(|t| t == "del_rec"),
        "CTE name must not become table: {tables:?}"
    );
    assert!(
        !tables.iter().any(|t| t == "summary_cte"),
        "CTE name must not become table: {tables:?}"
    );
    assert!(tables.iter().any(|t| t == "deleted_items"));
    assert!(tables.iter().any(|t| t == "items"));
    assert!(tables.iter().any(|t| t == "metrics_log"));
}

#[test]
fn string_literals_containing_keywords_never_extract_phantom_tables() {
    let sql = r#"
INSERT INTO audit_logs (action, query)
VALUES ('DELETE', 'SELECT * FROM phantom_table WHERE status = ''ACTIVE''');
"#;
    let tables = table_names(sql);
    assert_eq!(tables, vec!["audit_logs".to_string()]);
    assert!(!tables.iter().any(|t| t == "phantom_table"));
    assert!(!tables.iter().any(|t| t == "ACTIVE"));
}

#[test]
fn postgresql_dollar_quotes_typecasts_from_only_and_tvfs() {
    let sql = r#"
SELECT id::text, unnest(tags)
FROM ONLY accounts
JOIN unnest(items) AS u(item_id) ON accounts.id = u.item_id
RETURNING id;
"#;
    let tables = table_names(sql);
    assert_eq!(tables, vec!["accounts".to_string()]);
    assert!(!tables.iter().any(|t| t == "ONLY"));
    assert!(!tables.iter().any(|t| t == "unnest"));
}

#[test]
fn tsql_bracket_quotes_hints_and_temp_tables_ignored() {
    let sql = r#"
SELECT c.id, s.value
FROM [dbo].[customers] c WITH (NOLOCK)
CROSS APPLY STRING_SPLIT(c.tags, ',') s
JOIN #temp_discounts d ON c.id = d.customer_id;
"#;
    let tables = table_names(sql);
    assert!(
        tables.iter().any(|t| t == "dbo.customers"),
        "got {tables:?}"
    );
    assert!(!tables.iter().any(|t| t.eq_ignore_ascii_case("STRING_SPLIT")));
    assert!(!tables.iter().any(|t| t == "#temp_discounts"));
}

#[test]
fn mysql_backticks_and_json_table() {
    let sql = r#"
SELECT *
FROM `ecommerce`.`order_items` oi
STRAIGHT_JOIN JSON_TABLE(oi.attributes, '$[*]' COLUMNS (id INT PATH '$.id')) jt;
"#;
    let tables = table_names(sql);
    assert_eq!(tables, vec!["ecommerce.order_items".to_string()]);
    assert!(!tables.iter().any(|t| t.eq_ignore_ascii_case("JSON_TABLE")));
}

#[test]
fn bigquery_wildcards_and_unnest() {
    let sql = r#"
SELECT visit_id
FROM `my-bq-project.analytics.sessions_*`
CROSS JOIN UNNEST(hits) AS hit
WHERE _TABLE_SUFFIX BETWEEN '20260101' AND '20260131';
"#;
    let tables = table_names(sql);
    assert_eq!(
        tables,
        vec!["my-bq-project.analytics.sessions_*".to_string()]
    );
    assert!(!tables.iter().any(|t| t.eq_ignore_ascii_case("UNNEST")));
}

#[test]
fn plsql_dual_and_xml_table_ignored() {
    let sql = r#"
SELECT 1 FROM DUAL;
SELECT * FROM XMLTABLE('/root' PASSING xml_col);
"#;
    let tables = table_names(sql);
    assert!(
        tables.is_empty(),
        "DUAL is Oracle pseudo-table and XMLTABLE is a function; got {tables:?}"
    );
}

#[test]
fn clickhouse_final_sample_and_numbers_function() {
    let sql = r#"
SELECT event_time
FROM user_events FINAL
SAMPLE 0.1
JOIN numbers(100) n ON user_events.id = n.number;
"#;
    let tables = table_names(sql);
    assert_eq!(tables, vec!["user_events".to_string()]);
    assert!(!tables.iter().any(|t| t.eq_ignore_ascii_case("FINAL")));
    assert!(!tables.iter().any(|t| t.eq_ignore_ascii_case("SAMPLE")));
    assert!(!tables.iter().any(|t| t.eq_ignore_ascii_case("numbers")));
}

#[test]
fn templated_identifiers_and_block_script() {
    let sql = r#"
BEGIN
    DROP TABLE IF EXISTS ${tracker.main_query_result};

    CREATE TABLE IF NOT EXISTS ${tracker.main_query_result}(
        id INT
    );

    CREATE TABLE IF NOT EXISTS {DB_NAME}.bundle_placements (
        timestamp DateTime
    );

    CREATE TABLE IF NOT EXISTS {{BIG_QUERY_DATASET}}.clicktype_rates_history (
        tb_id INT64
    );

    CREATE TABLE IF NOT EXIST legacy_table (
        col1 STRING
    );
END
"#;
    let ops = extract_sql_table_ops(sql);
    let leaf_names: Vec<&str> = ops.iter().map(|o| o.table_name.as_str()).collect();
    assert!(
        leaf_names.contains(&"main_query_result"),
        "expected main_query_result, got {ops:?}"
    );
    assert!(
        leaf_names.contains(&"bundle_placements"),
        "expected bundle_placements, got {ops:?}"
    );
    assert!(
        leaf_names.contains(&"clicktype_rates_history"),
        "expected clicktype_rates_history, got {ops:?}"
    );
    assert!(
        leaf_names.contains(&"legacy_table"),
        "expected legacy_table, got {ops:?}"
    );
    for kw in ["IF", "NOT", "EXISTS", "EXIST"] {
        assert!(
            !leaf_names.iter().any(|t| t.eq_ignore_ascii_case(kw)),
            "keyword `{kw}` leaked as table: {ops:?}"
        );
    }
}

#[test]
fn soql_custom_objects_and_child_sub_select() {
    let sql = r#"
SELECT Id, Name, (SELECT LastName FROM Contacts)
FROM Account__c
WHERE IsActive__c = TRUE;
"#;
    let tables = table_names(sql);
    assert!(tables.iter().any(|t| t == "Account__c"), "got {tables:?}");
    assert!(!tables.iter().any(|t| t.eq_ignore_ascii_case("TRUE")));
}

// ============================================================================
// SqlParserFalsePositiveTests.cs (9)
// ============================================================================

#[test]
fn is_valid_table_identifier_rejects_temporary_tables_and_table_valued_functions() {
    for bad_ident in [
        "temp_test_ids",
        "temp_frontier",
        "temp_target_names",
        "temp_del_subpath_nodes",
        "temp_del_ws_nodes",
        "tmp_cache",
        "#local_temp",
        "##global_temp",
        "@tblVar",
        "table_",
    ] {
        let sql = format!("SELECT * FROM {bad_ident}");
        let ops = extract_sql_table_ops_nested(&sql);
        assert!(
            ops.is_empty(),
            "Expected `{bad_ident}` to be rejected as table, got {ops:?}"
        );
    }

    for tvf in [
        "json_each",
        "json_tree",
        "string_split",
        "openjson",
        "generate_series",
    ] {
        let sql = format!("SELECT * FROM {tvf}(arg)");
        let ops = extract_sql_table_ops_nested(&sql);
        assert!(
            ops.is_empty(),
            "Expected TVF `{tvf}` to be rejected, got {ops:?}"
        );
    }

    for good in ["orders", "users", "accounts_payable", "nodes"] {
        let sql = format!("SELECT * FROM {good}");
        let ops = extract_sql_table_ops_nested(&sql);
        assert_eq!(
            ops.iter().map(|o| o.table_name.as_str()).collect::<Vec<_>>(),
            vec![good],
            "Expected legitimate table `{good}`"
        );
    }
}

#[test]
fn extract_sql_dependencies_ignores_comments_with_from_or_into_keywords() {
    let sql1 = r#"
SELECT id, name FROM nodes
-- Pass 2: Property matching for nodes that don't embed the relative path into their ID
WHERE id = @id
"#;
    let t1 = nested_table_names(sql1);
    assert_eq!(t1, vec!["nodes".to_string()]);
    assert!(!t1.iter().any(|t| t == "their"));

    let sql2 = r#"
SELECT id FROM methods
-- Anchor: direct calls or uses from test methods
WHERE is_test = 1
"#;
    let t2 = nested_table_names(sql2);
    assert_eq!(t2, vec!["methods".to_string()]);
    assert!(!t2.iter().any(|t| t == "test"));

    let sql3 = "SELECT id, price FROM orders /* insert into their records later */ WHERE id = @id";
    let t3 = nested_table_names(sql3);
    assert_eq!(t3, vec!["orders".to_string()]);
    assert!(!t3.iter().any(|t| t == "their"));
}

#[test]
fn extract_sql_dependencies_handles_cte_with_column_list_without_extracting_cte_name_as_table() {
    let sql = r#"
WITH RECURSIVE del_rec(id) AS (
    SELECT id FROM deleted_items
    UNION ALL
    SELECT c.id FROM items c JOIN del_rec d ON c.parent_id = d.id
)
SELECT * FROM del_rec
"#;
    let tables = nested_table_names(sql);
    assert!(!tables.iter().any(|t| t == "del_rec"), "got {tables:?}");
    assert!(tables.iter().any(|t| t == "deleted_items"));
    assert!(tables.iter().any(|t| t == "items"));
}

#[test]
fn extract_sql_dependencies_handles_multiple_ctes_with_column_lists() {
    let sql = r#"
WITH RECURSIVE del_rec(id) AS (
    SELECT id FROM deleted_items
),
del_nodes(id, parent_id) AS (
    SELECT id, parent_id FROM graph_nodes
)
SELECT * FROM del_rec JOIN del_nodes ON del_rec.id = del_nodes.id
"#;
    let tables = nested_table_names(sql);
    assert!(!tables.iter().any(|t| t == "del_rec"));
    assert!(!tables.iter().any(|t| t == "del_nodes"));
    assert!(tables.iter().any(|t| t == "deleted_items"));
    assert!(tables.iter().any(|t| t == "graph_nodes"));
}

#[test]
fn extract_sql_dependencies_ignores_table_valued_functions_in_from_and_join() {
    let t1 = nested_table_names("SELECT value FROM json_each(@namesJson)");
    assert!(!t1.iter().any(|t| t == "json_each"));

    let t2 = nested_table_names(
        "SELECT c.id, jt.value FROM customers c JOIN json_tree(c.details) jt WHERE jt.type = 'text'",
    );
    assert_eq!(t2, vec!["customers".to_string()]);
    assert!(!t2.iter().any(|t| t == "json_tree"));

    let t3 = nested_table_names("SELECT * FROM STRING_SPLIT(@tags, ',')");
    assert!(!t3.iter().any(|t| t.eq_ignore_ascii_case("string_split")));
}

#[test]
fn extract_sql_dependencies_ignores_create_temp_table_and_temporary_tables() {
    let t1 = nested_table_names("CREATE TEMP TABLE IF NOT EXISTS temp_test_ids (id TEXT PRIMARY KEY)");
    assert!(t1.is_empty(), "got {t1:?}");

    let t2 = nested_table_names("CREATE TEMPORARY TABLE temp_del_ws_nodes AS SELECT id FROM nodes");
    assert!(!t2.iter().any(|t| t == "temp_del_ws_nodes"), "got {t2:?}");

    let t3 = nested_table_names("SELECT * FROM temp_frontier");
    assert!(t3.is_empty(), "got {t3:?}");
}

#[test]
fn extract_sql_dependencies_ignores_cut_off_interpolation_fragments() {
    let tables = nested_table_names("SELECT * FROM table_");
    assert!(
        tables.is_empty(),
        "trailing underscore must be rejected, got {tables:?}"
    );
}

#[test]
fn try_detect_sql_dependencies_captures_writes_inside_data_modifying_ctes() {
    let update_cte = r#"
WITH touched AS (
    UPDATE user_sessions
    SET last_seen_at = NOW()
    WHERE id = $1
    RETURNING user_id
)
SELECT u.id, u.email
FROM users u
JOIN touched t ON t.user_id = u.id
"#;
    let update_ops = extract_sql_table_ops_nested(update_cte);
    assert!(
        update_ops
            .iter()
            .any(|o| o.rel_kind == RelationshipKind::WritesTo && o.table_name == "user_sessions"),
        "got {update_ops:?}"
    );
    assert!(
        update_ops
            .iter()
            .any(|o| o.rel_kind == RelationshipKind::ReadsFrom && o.table_name == "users"),
        "got {update_ops:?}"
    );
    assert!(!update_ops.iter().any(|o| o.table_name == "touched"));

    let insert_cte = r#"
WITH inserted AS (
    INSERT INTO outbox (event_type, payload)
    VALUES ($1, $2)
    RETURNING id
)
SELECT id FROM inserted
"#;
    let insert_ops = extract_sql_table_ops_nested(insert_cte);
    assert!(
        insert_ops
            .iter()
            .any(|o| o.rel_kind == RelationshipKind::WritesTo && o.table_name == "outbox"),
        "got {insert_ops:?}"
    );
    assert!(!insert_ops.iter().any(|o| o.table_name == "inserted"));

    let delete_cte = r#"
WITH removed AS (
    DELETE FROM stale_tokens
    WHERE expires_at < NOW()
    RETURNING user_id
)
SELECT user_id FROM removed
"#;
    let delete_ops = extract_sql_table_ops_nested(delete_cte);
    assert!(
        delete_ops
            .iter()
            .any(|o| o.rel_kind == RelationshipKind::WritesTo && o.table_name == "stale_tokens"),
        "got {delete_ops:?}"
    );
    assert!(!delete_ops.iter().any(|o| o.table_name == "removed"));
}

#[test]
fn sql_dialect_parser_handles_real_world_postgres_and_tsql_constructs_without_dropping_statements() {
    let pg_sql = r#"
SELECT * FROM pg_input_error_info('junk', 'bool');
INSERT INTO foo (bar, baz) VALUES (1, 'var')
ON CONFLICT (bar) DO UPDATE SET baz = EXCLUDED.baz || ' (old)';
SELECT a.id FROM orders a
JOIN LATERAL (SELECT * FROM order_items i WHERE i.order_id = a.id) li ON true
LEFT JOIN customers c ON c.id = a.customer_id;
"#;
    let pg_ops = extract_sql_table_ops(pg_sql);
    assert!(
        pg_ops
            .iter()
            .any(|o| o.table_name == "foo" && o.rel_kind == RelationshipKind::WritesTo),
        "got {pg_ops:?}"
    );
    for tbl in ["orders", "order_items", "customers"] {
        assert!(
            pg_ops
                .iter()
                .any(|o| o.table_name == tbl && o.rel_kind == RelationshipKind::ReadsFrom),
            "missing `{tbl}` in {pg_ops:?}"
        );
    }

    let tsql = r#"
DELETE TOP (20) FROM Purchasing.PurchaseOrderDetail WHERE DueDate < '20200101'
GO
UPDATE cc SET cc.Name = 'x' FROM Integration.CityChanges AS cc
GO
CREATE PROCEDURE Integration.LoadDates @Year int
WITH EXECUTE AS OWNER
AS
BEGIN
    BEGIN TRAN;
    IF NOT EXISTS (SELECT 1 FROM Dimension.[Date])
    BEGIN
        INSERT Dimension.[Date] (Id) VALUES (1);
    END
END
"#;
    let tsql_ops = extract_sql_table_ops(tsql);
    assert!(
        tsql_ops.iter().any(|o| {
            o.table_name == "PurchaseOrderDetail" && o.rel_kind == RelationshipKind::WritesTo
        }),
        "got {tsql_ops:?}"
    );
    assert!(
        tsql_ops.iter().any(|o| {
            o.table_name == "CityChanges" && o.rel_kind == RelationshipKind::ReadsFrom
        }),
        "got {tsql_ops:?}"
    );
    assert!(
        tsql_ops
            .iter()
            .any(|o| o.table_name == "Date" && o.rel_kind == RelationshipKind::WritesTo),
        "got {tsql_ops:?}"
    );
}

// ============================================================================
// SqlDataSchemaAndProceduresTests.cs (2 non-duplicate tests)
// ============================================================================

#[test]
fn orm_schema_enricher_ef_core_entities_without_sql_files_extracts_columns_and_foreign_key_references()
{
    let ws = TempWorkspace::new("orm_er");
    ws.write("Shop.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write(
        "Models.cs",
        r#"using System.ComponentModel.DataAnnotations;
using System.ComponentModel.DataAnnotations.Schema;

namespace Shop;

[Table("customers")]
public class Customer
{
    [Key]
    public int Id { get; set; }
    [Required]
    public string Email { get; set; } = "";
}

[Table("orders")]
public class Order
{
    [Key]
    public int Id { get; set; }
    public int CustomerId { get; set; }
    public Customer? Customer { get; set; }
    public decimal Total { get; set; }
}
"#,
    );

    let store = ws.scan();
    let fk_rows = query_pairs(
        &store,
        "MATCH (c:Table)-[:REFERENCES]->(p:Table) RETURN c.name, p.name",
    );
    assert!(
        fk_rows
            .iter()
            .any(|(c, p)| c.eq_ignore_ascii_case("orders") && p.eq_ignore_ascii_case("customers")),
        "Expected orders -[:REFERENCES]-> customers, got {fk_rows:?}"
    );

    let er = AnalysisService::new(&store)
        .export_diagram(DiagramFormat::Mermaid, DiagramType::ErSchema, None, true)
        .expect("export erDiagram");
    assert!(er.starts_with("erDiagram"), "got:\n{er}");
    assert!(
        er.contains("customers ||--o{ orders : references"),
        "expected FK relation in erDiagram:\n{er}"
    );
    assert!(er.contains("Id PK"), "expected Id PK in erDiagram:\n{er}");
    assert!(
        er.contains("CustomerId FK"),
        "expected CustomerId FK in erDiagram:\n{er}"
    );
}

#[test]
fn tsql_dialect_parses_trigger_with_inline_body_and_alter_table_foreign_key() {
    let sql = r#"
CREATE TABLE dbo.Invoices (
    Id INT PRIMARY KEY,
    CustomerId INT NOT NULL
);

ALTER TABLE dbo.Invoices
    ADD CONSTRAINT FK_Invoices_Customers FOREIGN KEY (CustomerId) REFERENCES dbo.Customers(Id);

CREATE TRIGGER dbo.trg_Invoices_Audit
ON dbo.Invoices
AFTER INSERT, UPDATE
AS
BEGIN
    INSERT INTO dbo.InvoiceAudit (InvoiceId)
    SELECT Id FROM dbo.Invoices;
END
"#;

    let ddl = extract_sql_ddl_relations(sql);
    assert!(
        ddl.fk_references
            .iter()
            .any(|((_, src), (_, tgt))| src == "Invoices" && tgt == "Customers"),
        "Expected FK Invoices -> Customers, got {:?}",
        ddl.fk_references
    );

    let ws = TempWorkspace::new("tsql_trig");
    ws.write("schema.sql", sql);
    let store = ws.scan();

    let procs = query_pairs(
        &store,
        "MATCH (p:Procedure) RETURN p.name, p.sub_kind",
    );
    assert!(
        procs
            .iter()
            .any(|(n, sk)| n == "trg_Invoices_Audit" && sk == "trigger"),
        "Expected trg_Invoices_Audit trigger, got {procs:?}"
    );

    let trig_edges = query_pairs(
        &store,
        "MATCH (t:Table)-[:TRIGGERS]->(p:Procedure) RETURN t.name, p.name",
    );
    assert!(
        trig_edges
            .iter()
            .any(|(t, p)| t == "Invoices" && p == "trg_Invoices_Audit"),
        "Expected Invoices -[:TRIGGERS]-> trg_Invoices_Audit, got {trig_edges:?}"
    );

    let proc_writes = query_pairs(
        &store,
        "MATCH (p:Procedure)-[:WRITES_TO]->(t:Table) RETURN p.name, t.name",
    );
    assert!(
        proc_writes
            .iter()
            .any(|(p, t)| p == "trg_Invoices_Audit" && t == "InvoiceAudit"),
        "Expected trg_Invoices_Audit -[:WRITES_TO]-> InvoiceAudit, got {proc_writes:?}"
    );
}
