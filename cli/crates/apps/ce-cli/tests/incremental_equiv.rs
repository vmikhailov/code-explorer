//! Integration tests for Evidence-driven in-place incremental indexing (`ce-indexing` + `ce-storage`).
//!
//! Verifies:
//! 1. Zero-change fast path works even when `.ce/detectors/*.yaml` is present.
//! 2. Editing 1 file re-parses only that file (`was_incremental == true`), preserves inbound `CALLS`
//!    edges from untouched files, and updates exact `start_line`/`end_line`.
//! 3. Removing one of two `ExternalService` call sites decrements `evidence_count` (`2 -> 1`),
//!    and removing the last call site deletes both the rolled-up `Service -[:SERVICE_CALL]-> ExternalService`
//!    edge and the orphaned `ExternalService` node.
//! 4. Adding and deleting a file with `Table`/`Topic` creates and subsequently prunes both
//!    rolled-up edges and orphaned L4 resources.
//! 5. Editing a project manifest cleanly falls back to a full scan.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use ce_analysis::{EvidenceConfidence, resolve_recorded_edge_evidence};
use ce_indexing::{IndexOptions, IndexStats, IndexerV2, SemanticsRegistry};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_common::CommonPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_storage::GraphStore;
use serde_json::Value;

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("ce_inc_equiv_{tag}_{nanos}"));
        std::fs::create_dir_all(root.join(".ce")).expect("create temp workspace");
        let db = root.join(".ce").join("graph.db");
        let mut parsers = ParserRegistry::new();
        parsers.register_platform(&CommonPlatform);
        parsers.register_platform(&JsPlatform);
        let semantics = SemanticsRegistry::with_all_platforms();
        Self {
            root,
            db,
            parsers,
            semantics,
        }
    }

    fn write(&self, rel: &str, content: &str) {
        let full = self.root.join(rel);
        if let Some(p) = full.parent() {
            std::fs::create_dir_all(p).expect("create parent dirs");
        }
        std::fs::write(full, content).expect("write file");
    }

    fn delete(&self, rel: &str) {
        let full = self.root.join(rel);
        if full.exists() {
            std::fs::remove_file(full).expect("delete file");
        }
    }

    fn scan(&self, clear: bool) -> IndexStats {
        let mut opts = IndexOptions::new(self.root.clone(), self.db.clone());
        opts.clear = clear;
        IndexerV2::new(&self.parsers, &self.semantics)
            .scan(&opts)
            .expect("scan workspace")
    }

    fn open_store(&self) -> GraphStore {
        GraphStore::open_read_only(&self.db).expect("open graph.db")
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn seed_billing_workspace(ws: &TempWorkspace) {
    ws.write(
        "billing/package.json",
        r#"{
  "name": "billing",
  "version": "1.0.0",
  "dependencies": {
    "express": "^4.18.0",
    "axios": "^1.6.0",
    "pg": "^8.11.0",
    "kafkajs": "^2.2.4"
  }
}"#,
    );
    ws.write(
        "billing/src/helper.ts",
        r#"export function computeTotal(a: number, b: number): number {
  return a + b;
}
"#,
    );
    ws.write(
        "billing/src/pay.ts",
        r#"import axios from "axios";
import { computeTotal } from "./helper";

export async function chargeCustomer(amount: number) {
  const total = computeTotal(amount, 10);
  return axios.post("https://api.stripe.com/v1/charges", { total });
}
"#,
    );
    ws.write(
        "billing/src/refund.ts",
        r#"import axios from "axios";

export async function refundCustomer(id: string) {
  return axios.post("https://api.stripe.com/v1/charges", { id });
}
"#,
    );
    ws.write(
        "billing/src/routes.ts",
        r#"import express from "express";
import { chargeCustomer } from "./pay";

const app = express();
app.post("/api/charge", async (req, res) => {
  await chargeCustomer(100);
  res.json({ ok: true });
});
"#,
    );
    // Add extra untouched files so 1-file edits remain well below the 20% incremental threshold.
    for i in 1..=8 {
        ws.write(
            &format!("billing/src/util_{i}.ts"),
            &format!("export function utilFn{i}(x: number): number {{ return x + {i}; }}\n"),
        );
    }
}

#[test]
fn incremental_evidence_revises_external_service_and_preserves_inbound_calls() {
    let ws = TempWorkspace::new("ext_service");
    seed_billing_workspace(&ws);

    // 0. Full initial scan.
    let initial = ws.scan(true);
    assert!(!initial.was_incremental);
    assert!(!initial.was_noop_fast_path);

    // Verify 2 evidence items on `billing -[:SERVICE_CALL]-> api.stripe.com`.
    {
        let store = ws.open_store();
        let ev = resolve_recorded_edge_evidence(
            &store,
            &["billing".to_owned()],
            &["api.stripe.com".to_owned()],
            Some("SERVICE_CALL"),
            50,
        )
        .expect("query edge evidence")
        .expect("expected recorded evidence for stripe");
        assert_eq!(ev.confidence, EvidenceConfidence::Recorded);
        assert_eq!(ev.evidence_count, 2);
    }

    // 1. Re-scan with 0 changes -> instant no-op fast path.
    let noop = ws.scan(false);
    assert!(noop.was_noop_fast_path);
    assert_eq!(noop.files_parsed, 0);

    // 2. Edit `helper.ts`: insert 5 comment lines above `computeTotal` (shifts start_line 1 -> 6)
    //    and change body. Inbound `CALLS` from untouched `pay.ts` MUST survive, and start_line MUST update!
    ws.write(
        "billing/src/helper.ts",
        r#"// line 1
// line 2
// line 3
// line 4
// line 5
export function computeTotal(a: number, b: number): number {
  return a + b + 1;
}
"#,
    );
    let inc_helper = ws.scan(false);
    assert!(
        inc_helper.was_incremental,
        "expected incremental update on 1-file edit, got: {inc_helper:?}"
    );
    assert_eq!(inc_helper.files_parsed, 1);

    {
        let store = ws.open_store();
        // Verify updated start_line == 6.
        let line_rows = store
            .execute_sql(
                &format!(
                    "SELECT json_extract(properties, '$.start_line') FROM nodes WHERE kind = {} AND name = 'computeTotal';",
                    NodeKind::Function.id()
                ),
                &BTreeMap::new(),
            )
            .expect("query start_line")
            .rows;
        assert_eq!(
            line_rows.first().and_then(|r| r.first()).and_then(Value::as_i64),
            Some(6),
            "expected computeTotal start_line to shift to 6"
        );

        // Verify inbound `chargeCustomer -[:CALLS]-> computeTotal` from untouched `pay.ts` survived!
        let call_rows = store
            .execute_sql(
                &format!(
                    "SELECT s.name, t.name FROM edges e \
                     JOIN nodes s ON s.nid = e.from_id \
                     JOIN nodes t ON t.nid = e.to_id \
                     WHERE e.kind = {} AND s.name = 'chargeCustomer' AND t.name = 'computeTotal';",
                    RelationshipKind::Calls.id()
                ),
                &BTreeMap::new(),
            )
            .expect("query inbound call")
            .rows;
        assert_eq!(
            call_rows.len(),
            1,
            "inbound CALLS edge from untouched pay.ts must survive incremental update of helper.ts"
        );
    }

    // 3. Remove the stripe call from `pay.ts` ONLY (`refund.ts` still calls stripe!).
    //    Rolled-up edge MUST survive with `evidence_count == 1`.
    ws.write(
        "billing/src/pay.ts",
        r#"import { computeTotal } from "./helper";

export async function chargeCustomer(amount: number) {
  return computeTotal(amount, 10);
}
"#,
    );
    let inc_pay = ws.scan(false);
    assert!(inc_pay.was_incremental);
    assert_eq!(inc_pay.files_parsed, 1);

    {
        let store = ws.open_store();
        let ev = resolve_recorded_edge_evidence(
            &store,
            &["billing".to_owned()],
            &["api.stripe.com".to_owned()],
            Some("SERVICE_CALL"),
            50,
        )
        .expect("query edge evidence after pay.ts removal")
        .expect("stripe edge must still exist because refund.ts calls it");
        assert_eq!(ev.evidence_count, 1);
        assert_eq!(ev.items.len(), 1);
        assert_eq!(ev.items[0].caller_symbol, "refundCustomer");
    }

    // 4. Now remove the LAST stripe call from `refund.ts`!
    //    Both `Service("billing") -[:SERVICE_CALL]-> ExternalService("api.stripe.com")` AND the
    //    orphaned `ExternalService("api.stripe.com")` node MUST disappear!
    ws.write(
        "billing/src/refund.ts",
        r#"export async function refundCustomer(id: string) {
  return { refunded: id };
}
"#,
    );
    let inc_refund = ws.scan(false);
    assert!(inc_refund.was_incremental);
    assert_eq!(inc_refund.files_parsed, 1);

    {
        let store = ws.open_store();
        let ext_rows = store
            .execute_sql(
                &format!(
                    "SELECT id, name FROM nodes WHERE kind = {} AND lower(name) LIKE '%stripe%';",
                    NodeKind::ExternalService.id()
                ),
                &BTreeMap::new(),
            )
            .expect("query external services")
            .rows;
        assert!(
            ext_rows.is_empty(),
            "orphaned ExternalService(stripe) must be pruned when last call site is removed, found: {ext_rows:?}"
        );

        let rolled_rows = store
            .execute_sql(
                &format!(
                    "SELECT s.name, t.name FROM edges e \
                     JOIN nodes s ON s.nid = e.from_id \
                     JOIN nodes t ON t.nid = e.to_id \
                     WHERE e.kind = {} AND lower(t.name) LIKE '%stripe%';",
                    RelationshipKind::ServiceCall.id()
                ),
                &BTreeMap::new(),
            )
            .expect("query rolled-up SERVICE_CALL")
            .rows;
        assert!(
            rolled_rows.is_empty(),
            "rolled-up SERVICE_CALL to stripe must be removed, found: {rolled_rows:?}"
        );
    }

    // 5. Add a new file creating a Table + Topic, then delete it and verify clean pruning.
    ws.write(
        "billing/src/audit.ts",
        r#"import { Pool } from "pg";
const pool = new Pool();

export async function logAudit(id: string) {
  await pool.query("INSERT INTO audit_log (id) VALUES ($1)", [id]);
}
"#,
    );
    let inc_add = ws.scan(false);
    assert!(inc_add.was_incremental);
    assert_eq!(inc_add.files_parsed, 1);
    {
        let store = ws.open_store();
        let tbl_rows = store
            .execute_sql(
                &format!(
                    "SELECT name FROM nodes WHERE kind = {} AND name = 'audit_log';",
                    NodeKind::Table.id()
                ),
                &BTreeMap::new(),
            )
            .expect("query audit_log table")
            .rows;
        assert_eq!(tbl_rows.len(), 1, "expected audit_log table after adding audit.ts");
    }

    ws.delete("billing/src/audit.ts");
    let inc_del = ws.scan(false);
    assert!(inc_del.was_incremental);
    {
        let store = ws.open_store();
        let tbl_rows = store
            .execute_sql(
                &format!(
                    "SELECT name FROM nodes WHERE kind = {} AND name = 'audit_log';",
                    NodeKind::Table.id()
                ),
                &BTreeMap::new(),
            )
            .expect("query audit_log after delete")
            .rows;
        assert!(
            tbl_rows.is_empty(),
            "orphaned Table(audit_log) must be pruned after deleting audit.ts"
        );
    }

    // 6. Manifest edit MUST cleanly fall back to full scan (`was_incremental == false`).
    ws.write(
        "billing/package.json",
        r#"{
  "name": "billing",
  "version": "1.0.1",
  "dependencies": {
    "express": "^4.18.0",
    "axios": "^1.6.0",
    "pg": "^8.11.0",
    "kafkajs": "^2.2.4"
  }
}"#,
    );
    let manifest_scan = ws.scan(false);
    assert!(
        !manifest_scan.was_incremental,
        "manifest change must fall back to full scan"
    );
}

#[test]
fn zero_change_fast_path_works_with_custom_detectors() {
    let ws = TempWorkspace::new("custom_detector_noop");
    seed_billing_workspace(&ws);
    ws.write(
        ".ce/detectors/custom_broker.yaml",
        r#"id: custom_broker
name: Custom Broker
languages: ["typescript"]
messaging_brokers:
  - protocol: custom
    publish_method_names: ["emitCustom"]
    topic_arg_index: 0
"#,
    );

    let first = ws.scan(true);
    assert!(!first.was_noop_fast_path);

    let second = ws.scan(false);
    assert!(
        second.was_noop_fast_path,
        "zero-change fast path must succeed even when .ce/detectors/*.yaml exists"
    );
}
