//! End-to-end verification of Creation-Time Evidence across `ce-indexing`, `ce-analysis`,
//! `ce-server` (MCP `get_evidence`), and `ce-http-server`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use ce_analysis::{
    EvidenceConfidence, get_database_evidence, get_edge_evidence, get_node_evidence,
    resolve_recorded_edge_evidence,
};
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_common::CommonPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_server::{CodeExplorerDispatcher, ToolDispatcher};
use ce_storage::GraphStore;
use serde_json::{Value, json};

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("ce_evidence_e2e_{tag}_{nanos}"));
        std::fs::create_dir_all(root.join(".ce")).expect("create temp workspace");
        let db = root.join(".ce").join("graph.db");
        Self { root, db }
    }

    fn write(&self, rel: &str, content: &str) {
        let full = self.root.join(rel);
        if let Some(p) = full.parent() {
            std::fs::create_dir_all(p).expect("create parent dirs");
        }
        std::fs::write(full, content).expect("write file");
    }

    fn scan(&self) -> Arc<ParserRegistry> {
        let mut parsers = ParserRegistry::new();
        parsers.register_platform(&CommonPlatform);
        parsers.register_platform(&JsPlatform);
        let semantics = SemanticsRegistry::with_all_platforms();
        let mut opts = IndexOptions::new(self.root.clone(), self.db.clone());
        opts.clear = true;
        let indexer = IndexerV2::new(&parsers, &semantics);
        indexer.scan(&opts).expect("scan workspace");
        Arc::new(parsers)
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn creation_time_evidence_records_symbol_and_rolled_up_provenance_end_to_end() {
    let ws = TempWorkspace::new("full");

    // Service A ("billing") calls external service stripe on two exact lines and executes SQL UPDATE + SELECT.
    ws.write(
        "billing/package.json",
        r#"{
  "name": "billing",
  "version": "1.0.0",
  "dependencies": {
    "express": "^4.18.0",
    "pg": "^8.11.0",
    "axios": "^1.6.0"
  }
}"#,
    );
    ws.write(
        "billing/src/pay.ts",
        r#"import express from "express";
import axios from "axios";
import { Pool } from "pg";

const app = express();
const pool = new Pool();

export async function chargeCustomer(id: string) {
  await pool.query("UPDATE payments SET status = 'paid' WHERE id = $1", [id]);
  return axios.post("https://api.stripe.com/v1/charges", { id });
}

export async function refundCustomer(id: string) {
  await pool.query("SELECT id, status FROM payments WHERE id = $1", [id]);
  return axios.post("https://api.stripe.com/v1/refunds", { id });
}

app.post("/api/charge", (req, res) => res.json({ ok: true }));
"#,
    );

    let parsers = ws.scan();

    let store = GraphStore::open_read_only(&ws.db).expect("open graph.db");

    // 1. Verify rolled-up SERVICE_CALL edge carries creation-time `evidence_ids` & `evidence_count >= 2`.
    let sql = format!(
        "SELECT sf.name, st.name, json(e.properties) \
         FROM edges e \
         JOIN nodes sf ON sf.nid = e.from_id \
         JOIN nodes st ON st.nid = e.to_id \
         WHERE e.kind = {} AND st.kind = {} AND sf.kind IN ({}, {});",
        RelationshipKind::ServiceCall.id(),
        NodeKind::ExternalService.id(),
        NodeKind::Service.id(),
        NodeKind::Project.id(),
    );
    let rows = store
        .execute_sql(&sql, &BTreeMap::new())
        .expect("query rolled-up SERVICE_CALL")
        .rows;
    assert!(
        !rows.is_empty(),
        "expected rolled-up Service/Project -[:SERVICE_CALL]-> ExternalService edge"
    );
    let props: Value = match rows[0].get(2) {
        Some(Value::Object(_)) => rows[0][2].clone(),
        Some(Value::String(s)) => serde_json::from_str(s).expect("parse rolled-up JSON"),
        other => panic!("expected rolled-up edge properties JSON, got: {other:?}"),
    };
    let ev_ids = props["evidence_ids"]
        .as_array()
        .expect("evidence_ids array on rolled-up SERVICE_CALL");
    assert!(
        ev_ids.len() >= 2,
        "expected at least 2 contributing evidence_ids (chargeCustomer + refundCustomer), got: {props}"
    );
    assert!(
        props["evidence_count"].as_u64().unwrap_or(0) >= 2,
        "expected evidence_count >= 2, got: {props}"
    );

    // 2. Verify `ce_analysis::resolve_recorded_edge_evidence` hydrates exact call-site lines with `Recorded` confidence.
    let ext_name = rows[0]
        .get(1)
        .and_then(Value::as_str)
        .expect("external service name");
    let edge_ev = resolve_recorded_edge_evidence(
        &store,
        &["billing".to_owned()],
        &[ext_name.to_owned()],
        Some("SERVICE_CALL"),
        50,
    )
    .expect("resolve recorded edge evidence")
    .expect("expected Some(recorded edge evidence)");
    assert_eq!(edge_ev.confidence, EvidenceConfidence::Recorded);
    assert!(edge_ev.evidence_count >= 2);
    assert!(
        edge_ev.items.iter().any(|i| i.line_start == Some(10)),
        "expected exact call-site line 10 for stripe charge, got: {:?}",
        edge_ev.items
    );
    assert!(
        edge_ev.items.iter().any(|i| i.line_start == Some(15)),
        "expected exact call-site line 15 for stripe refund, got: {:?}",
        edge_ev.items
    );

    // 3. Verify `get_node_evidence` for ExternalService and Table returns recorded symbol-level provenance.
    let node_ev = get_node_evidence(&store, &[ext_name.to_owned()], Some("ExternalService"), 50)
        .expect("get_node_evidence");
    assert_eq!(node_ev.confidence, EvidenceConfidence::Recorded);
    assert!(
        node_ev.items.len() >= 2,
        "expected >= 2 evidence items for ExternalService, got: {:?}",
        node_ev.items
    );

    let tbl_ev = get_node_evidence(&store, &["payments".to_owned()], Some("Table"), 50)
        .expect("get_node_evidence table");
    assert_eq!(tbl_ev.confidence, EvidenceConfidence::Recorded);
    assert!(
        tbl_ev
            .items
            .iter()
            .any(|i| i.operation.eq_ignore_ascii_case("UPDATE")),
        "expected UPDATE operation recorded on payments table, got: {:?}",
        tbl_ev.items
    );
    assert!(
        tbl_ev
            .items
            .iter()
            .any(|i| i.operation.eq_ignore_ascii_case("SELECT")),
        "expected SELECT operation recorded on payments table, got: {:?}",
        tbl_ev.items
    );

    // 4. Verify `get_database_evidence` and `get_edge_evidence` work cleanly.
    let db_rows = store
        .execute_sql(
            &format!("SELECT name FROM nodes WHERE kind = {};", NodeKind::Database.id()),
            &BTreeMap::new(),
        )
        .expect("query db")
        .rows;
    if let Some(db_name) = db_rows.first().and_then(|r| r.first()).and_then(Value::as_str) {
        let db_ev = get_database_evidence(&store, db_name, Some("billing"), 50)
            .expect("get_database_evidence");
        assert!(
            !db_ev.items.is_empty(),
            "expected non-empty database evidence for {db_name}"
        );
    }

    // 5. Verify MCP `get_evidence` tool dispatches cleanly for edge and node modes.
    let dispatcher =
        CodeExplorerDispatcher::new(Some(ws.root.clone()), Some(ws.db.clone()), parsers);
    let mcp_edge = dispatcher.call_tool(
        "get_evidence",
        &json!({
            "mode": "edge",
            "sourceId": "billing",
            "targetId": ext_name,
            "edgeKind": "SERVICE_CALL",
            "format": "json"
        }),
    );
    assert!(
        !mcp_edge.is_error,
        "MCP get_evidence edge failed: {:?}",
        mcp_edge
    );
    let ce_server::ContentBlock::Text { text } = &mcp_edge.content[0];
    let parsed_mcp: Value = serde_json::from_str(text).expect("valid MCP JSON");
    assert_eq!(parsed_mcp["confidence"], "recorded");
    assert!(parsed_mcp["evidenceCount"].as_u64().unwrap_or(0) >= 2);

    // 6. Directional isolation: reverse direction (`stripe -> billing`) must NOT fabricate evidence.
    let rev = get_edge_evidence(
        &store,
        &[ext_name.to_owned()],
        &["billing".to_owned()],
        Some("SERVICE_CALL"),
        50,
    )
    .expect("reverse edge evidence");
    assert_eq!(
        rev.items.len(),
        0,
        "reverse direction must not return forward evidence"
    );
}
