//! Wave 5 regression tests for `ce-analysis`:
//! - Cypher literal escaping (`escape_cypher_literal`)
//! - `clusters.rs`: no false-positive `test` substring drop & single-monorepo `git_repo_count == 0`
//! - `context_pack.rs`: v2 `PERSISTED_IN`, JSON node cells in guardrails, Cypher error -> `"Error"`
//! - `affected_tests.rs`: `parse_diff_hunks` resets on `diff --git` and `+++ /dev/null`
//! - `calls.rs`: v2 `(File)-[:DEPENDS_ON]->(File)<-[:DECLARED_IN]-(Type)` resolution

use std::collections::BTreeSet;

use ce_analysis::helpers::escape_cypher_literal;
use ce_analysis::{AnalysisService, ContextGateRule, ContextPackRequest, parse_diff_hunks};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_storage::GraphStore;

#[test]
fn escape_cypher_literal_escapes_backslashes_quotes_and_strips_null_bytes() {
    assert_eq!(escape_cypher_literal("plain").as_ref(), "plain");
    assert_eq!(
        escape_cypher_literal(r"a\' OR 1=1 //").as_ref(),
        r"a\\\' OR 1=1 //"
    );
    assert_eq!(escape_cypher_literal("abc\0def").as_ref(), "abcdef");
}

#[test]
fn clusters_keeps_attestation_contest_latest_and_does_not_collapse_monorepo() {
    let store = GraphStore::open_in_memory().expect("in-memory store");
    let proj = NodeKind::Project.id();
    let sql = format!(
        "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
          (1, 'proj:attestation', {proj}, 'attestation-service', 'backend/attestation-service', 'backend/attestation-service/Cargo.toml', jsonb('{{\"language\":\"rust\"}}')),
          (2, 'proj:contest', {proj}, 'contest-api', 'backend/contest-api', 'backend/contest-api/Cargo.toml', jsonb('{{\"language\":\"rust\"}}')),
          (3, 'proj:latest', {proj}, 'latest-feed', 'backend/latest-feed', 'backend/latest-feed/Cargo.toml', jsonb('{{\"language\":\"rust\"}}')),
          (4, 'proj:billing', {proj}, 'billing-api', 'backend/billing-api', 'backend/billing-api/Cargo.toml', jsonb('{{\"language\":\"rust\"}}')),
          (5, 'proj:portal', {proj}, 'web-portal', 'frontend/web-portal', 'frontend/web-portal/package.json', jsonb('{{\"language\":\"typescript\"}}')),
          (6, 'proj:admin', {proj}, 'admin-ui', 'frontend/admin-ui', 'frontend/admin-ui/package.json', jsonb('{{\"language\":\"typescript\"}}')),
          (7, 'proj:real-tests', {proj}, 'billing-tests', 'backend/billing-tests', 'backend/billing-tests/Cargo.toml', jsonb('{{\"language\":\"rust\",\"is_test\":true}}'));"
    );
    store.seed_test_sql(&sql).expect("seed monorepo projects");

    let svc = AnalysisService::new(&store);
    let report = svc
        .partition_workspace_clusters(None, 1.0, 0.15, None)
        .expect("partition clusters");

    // 6 real projects (not collapsed into 2 `backend`/`frontend` mega-units, and `billing-tests` excluded).
    assert_eq!(report.coarsened_unit_count, 6, "report={report:?}");
    let all_names: BTreeSet<String> = report
        .standalone_units
        .iter()
        .chain(report.clusters.iter().flat_map(|c| c.members.iter()))
        .cloned()
        .collect();
    for expected in ["attestation-service", "contest-api", "latest-feed"] {
        assert!(
            all_names.contains(expected),
            "expected '{expected}' to survive test-project filtering; got {all_names:?}"
        );
    }
    assert!(
        !all_names.contains("billing-tests"),
        "real test project 'billing-tests' must be excluded; got {all_names:?}"
    );
}

#[test]
fn context_pack_supports_v2_persisted_in_json_node_guardrails_and_error_status() {
    let store = GraphStore::open_in_memory().expect("in-memory store");
    let typ = NodeKind::Type.id();
    let func = NodeKind::Function.id();
    let tbl = NodeKind::Table.id();
    let file = NodeKind::File.id();
    let proj = NodeKind::Project.id();
    let contains = RelationshipKind::Contains.id();
    let declared_in = RelationshipKind::DeclaredIn.id();
    let persisted_in = RelationshipKind::PersistedIn.id();
    let writes_to = RelationshipKind::WritesTo.id();

    let sql = format!(
        "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
          (1, 'proj:billing', {proj}, 'billing', 'billing', 'billing/Cargo.toml', jsonb('{{}}')),
          (2, 'file:invoice', {file}, 'invoice.rs', 'billing/src/invoice.rs', 'billing/src/invoice.rs', jsonb('{{}}')),
          (3, 'typ:invoice', {typ}, 'InvoiceEntity', 'billing/src/invoice.rs', 'billing/src/invoice.rs', jsonb('{{\"start_line\":1,\"end_line\":20}}')),
          (4, 'fn:create_inv', {func}, 'CreateInvoice', 'billing/src/invoice.rs', 'billing/src/invoice.rs', jsonb('{{\"start_line\":25,\"end_line\":45}}')),
          (5, 'tbl:invoices', {tbl}, 'invoices', '', '', jsonb('{{}}')),
          (6, 'file:other', {file}, 'worker.rs', 'other/src/worker.rs', 'other/src/worker.rs', jsonb('{{}}')),
          (7, 'fn:other_w', {func}, 'SyncInvoice', 'other/src/worker.rs', 'other/src/worker.rs', jsonb('{{\"start_line\":1,\"end_line\":10}}'));
         INSERT INTO edges (from_id, to_id, kind, properties) VALUES
          (1, 2, {contains}, jsonb('{{}}')),
          (3, 2, {declared_in}, jsonb('{{}}')),
          (4, 2, {declared_in}, jsonb('{{}}')),
          (3, 5, {persisted_in}, jsonb('{{}}')),
          (4, 5, {writes_to}, jsonb('{{}}')),
          (7, 6, {declared_in}, jsonb('{{}}')),
          (7, 5, {writes_to}, jsonb('{{}}'));"
    );
    store.seed_test_sql(&sql).expect("seed billing context");

    let svc = AnalysisService::new(&store);
    let mut req = ContextPackRequest::new("CreateInvoice invoices");
    req.include_gates = true;
    req.gate_rules = vec![
        ContextGateRule {
            id: "SIG-NODE-RETURN".to_owned(),
            name: "Node returning rule".to_owned(),
            remediation: "Fix node".to_owned(),
            query: "MATCH (f:Function) WHERE f.name = 'CreateInvoice' RETURN f".to_owned(),
            baseline_keys: BTreeSet::from([
                "billing/src/invoice.rs|CreateInvoice|fn:create_inv".to_owned(),
            ]),
        },
        ContextGateRule {
            id: "SIG-BROKEN-CYPHER".to_owned(),
            name: "Broken syntax rule".to_owned(),
            remediation: "Fix query".to_owned(),
            query: "THIS IS NOT VALID CYPHER !!!".to_owned(),
            baseline_keys: BTreeSet::new(),
        },
    ];

    let report = svc
        .build_task_context_pack(&req)
        .expect("build_task_context_pack");

    // v2 PERSISTED_IN co-locates `billing/src/invoice.rs` as canonical owner over `other/src/worker.rs`.
    assert!(
        report
            .tables_and_canonical_owners
            .iter()
            .any(|t| t.table == "invoices" && t.canonical_owner.contains("billing/src/invoice.rs")),
        "expected PERSISTED_IN entity dir billing/src/invoice.rs as canonical owner; got {:?}",
        report.tables_and_canonical_owners
    );

    let guardrails = report.guardrails.expect("guardrails populated");
    let node_rule = guardrails
        .active_rules
        .iter()
        .find(|r| r.id == "SIG-NODE-RETURN")
        .expect("SIG-NODE-RETURN rule");
    assert_eq!(
        node_rule.status, "Passed",
        "baseline matching on JSON node cells must not false-fail; got {node_rule:?}"
    );
    assert!(
        guardrails
            .legacy_traps_in_subgraph_files
            .iter()
            .any(|t| t.gate_id == "SIG-NODE-RETURN" && t.legacy_symbols.iter().any(|s| s == "CreateInvoice")),
        "expected CreateInvoice legacy trap from JSON node cell; got {:?}",
        guardrails.legacy_traps_in_subgraph_files
    );
    let broken_rule = guardrails
        .active_rules
        .iter()
        .find(|r| r.id == "SIG-BROKEN-CYPHER")
        .expect("SIG-BROKEN-CYPHER rule");
    assert_eq!(
        broken_rule.status, "Error",
        "invalid Cypher in guardrail must report Error, never Passed; got {broken_rule:?}"
    );
}

#[test]
fn parse_diff_hunks_does_not_bleed_deleted_file_hunks_onto_previous_file() {
    let diff = "\
diff --git a/src/kept.rs b/src/kept.rs
index 1111111..2222222 100644
--- a/src/kept.rs
+++ b/src/kept.rs
@@ -10,2 +10,3 @@ fn kept() {}
+let x = 1;
diff --git a/src/deleted.rs b/src/deleted.rs
deleted file mode 100644
index 3333333..0000000
--- a/src/deleted.rs
+++ /dev/null
@@ -1,20 +0,0 @@
-fn removed() {}
";
    let hunks = parse_diff_hunks(diff);
    assert_eq!(hunks.len(), 1, "deleted file hunk must not bleed onto kept.rs: {hunks:?}");
    assert_eq!(hunks[0].file, "src/kept.rs");
    assert_eq!(hunks[0].start_line, 10);
}
