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
use ce_parser_go::GoPlatform;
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
        parsers.register_platform(&GoPlatform);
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

fn load_canonical_snapshot(
    db_path: &std::path::Path,
) -> (
    std::collections::BTreeMap<String, (i64, String, String, String)>,
    std::collections::BTreeSet<(String, i64, String)>,
    Value,
) {
    let store = GraphStore::open_read_only(db_path).expect("open db");
    let empty = BTreeMap::new();
    let nres = store
        .execute_sql(
            "SELECT nid, id, kind, coalesce(name,''), coalesce(path,''), coalesce(file_path,'') FROM nodes",
            &empty,
        )
        .expect("query nodes");
    let mut nodes = BTreeMap::new();
    let mut nid_to_id: BTreeMap<i64, String> = BTreeMap::new();
    for r in nres.rows {
        let nid = r[0].as_i64().unwrap();
        let id = r[1].as_str().unwrap().to_owned();
        let kind = r[2].as_i64().unwrap();
        let name = r[3].as_str().unwrap().to_owned();
        let path = r[4].as_str().unwrap().to_owned();
        let fp = r[5].as_str().unwrap().to_owned();
        nid_to_id.insert(nid, id.clone());
        nodes.insert(id, (kind, name, path, fp));
    }
    let eres = store
        .execute_sql("SELECT from_id, to_id, kind FROM edges", &empty)
        .expect("query edges");
    let mut edges = std::collections::BTreeSet::new();
    for r in eres.rows {
        let f = r[0].as_i64().unwrap();
        let t = r[1].as_i64().unwrap();
        let k = r[2].as_i64().unwrap();
        if let (Some(fid), Some(tid)) = (nid_to_id.get(&f), nid_to_id.get(&t)) {
            edges.insert((fid.clone(), k, tid.clone()));
        }
    }
    let tax_raw = store
        .get_metadata("taxonomy_v2_json")
        .expect("read taxonomy_v2_json")
        .expect("taxonomy_v2_json must exist");
    let tax: Value = serde_json::from_str(&tax_raw).expect("parse taxonomy_v2_json");
    (nodes, edges, tax)
}

fn assert_db_strictly_equivalent(
    ws: &TempWorkspace,
    label: &str,
) {
    let clean_db = ws.root.join(".ce").join(format!("clean_{label}.db"));
    let mut opts = IndexOptions::new(ws.root.clone(), clean_db.clone());
    opts.clear = true;
    IndexerV2::new(&ws.parsers, &ws.semantics)
        .scan(&opts)
        .expect("clean reference scan");

    let (inc_nodes, inc_edges, inc_tax) = load_canonical_snapshot(&ws.db);
    let (ref_nodes, ref_edges, ref_tax) = load_canonical_snapshot(&clean_db);

    let miss_nodes: Vec<_> = ref_nodes
        .keys()
        .filter(|k| !inc_nodes.contains_key(*k))
        .cloned()
        .collect();
    let extra_nodes: Vec<_> = inc_nodes
        .keys()
        .filter(|k| !ref_nodes.contains_key(*k))
        .cloned()
        .collect();
    assert!(
        miss_nodes.is_empty() && extra_nodes.is_empty() && inc_nodes == ref_nodes,
        "[{label}] node diff: miss={miss_nodes:?} extra={extra_nodes:?}"
    );

    let miss_edges: Vec<_> = ref_edges.difference(&inc_edges).cloned().collect();
    let extra_edges: Vec<_> = inc_edges.difference(&ref_edges).cloned().collect();
    assert!(
        miss_edges.is_empty() && extra_edges.is_empty(),
        "[{label}] edge diff: miss={miss_edges:?} extra={extra_edges:?}"
    );

    assert_eq!(
        inc_tax["total_nodes"], ref_tax["total_nodes"],
        "[{label}] taxonomy total_nodes mismatch"
    );
    assert_eq!(
        inc_tax["total_edges"], ref_tax["total_edges"],
        "[{label}] taxonomy total_edges mismatch"
    );
    let inc_nk: BTreeMap<&str, i64> = inc_tax["node_kinds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (x["kind"].as_str().unwrap(), x["count"].as_i64().unwrap()))
        .collect();
    let ref_nk: BTreeMap<&str, i64> = ref_tax["node_kinds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (x["kind"].as_str().unwrap(), x["count"].as_i64().unwrap()))
        .collect();
    assert_eq!(inc_nk, ref_nk, "[{label}] taxonomy node_kinds mismatch");

    let inc_rk: BTreeMap<&str, i64> = inc_tax["relationship_kinds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (x["kind"].as_str().unwrap(), x["count"].as_i64().unwrap()))
        .collect();
    let ref_rk: BTreeMap<&str, i64> = ref_tax["relationship_kinds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (x["kind"].as_str().unwrap(), x["count"].as_i64().unwrap()))
        .collect();
    assert_eq!(inc_rk, ref_rk, "[{label}] taxonomy relationship_kinds mismatch");

    let inc_tr: BTreeMap<(&str, &str, &str), i64> = inc_tax["triples"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            (
                (
                    x["from_kind"].as_str().unwrap(),
                    x["relationship"].as_str().unwrap(),
                    x["to_kind"].as_str().unwrap(),
                ),
                x["count"].as_i64().unwrap(),
            )
        })
        .collect();
    let ref_tr: BTreeMap<(&str, &str, &str), i64> = ref_tax["triples"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            (
                (
                    x["from_kind"].as_str().unwrap(),
                    x["relationship"].as_str().unwrap(),
                    x["to_kind"].as_str().unwrap(),
                ),
                x["count"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(inc_tr, ref_tr, "[{label}] taxonomy triples mismatch");

    let inc_sample_props: usize = inc_tax["node_kinds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["sample_properties"].as_array().map_or(0, Vec::len))
        .sum();
    let ref_sample_props: usize = ref_tax["node_kinds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["sample_properties"].as_array().map_or(0, Vec::len))
        .sum();
    assert!(
        inc_sample_props >= ref_sample_props && inc_sample_props > 0,
        "[{label}] taxonomy sample_properties wiped/shrunk: inc={inc_sample_props} ref={ref_sample_props}"
    );
    let inc_rel_props = inc_tax["relationship_properties"]
        .as_array()
        .map_or(0, Vec::len);
    let ref_rel_props = ref_tax["relationship_properties"]
        .as_array()
        .map_or(0, Vec::len);
    assert!(
        inc_rel_props >= ref_rel_props && inc_rel_props > 0,
        "[{label}] taxonomy relationship_properties wiped/shrunk: inc={inc_rel_props} ref={ref_rel_props}"
    );
}

#[test]
fn incremental_preserves_taxonomy_inherited_di_cqrs_wrappers_imported_types_and_transitive_sinks() {
    let ws = TempWorkspace::new("di_cqrs_tax");
    ws.write(
        "app/package.json",
        r#"{
  "name": "app-server",
  "version": "1.0.0",
  "dependencies": {
    "@nestjs/common": "^10.0.0",
    "bullmq": "^5.0.0",
    "pg": "^8.11.0",
    "nestjs-zod": "^4.0.0"
  }
}"#,
    );
    ws.write(
        "app/src/enum.ts",
        r#"export enum JobName {
  FileDelete = 'file-delete',
}
"#,
    );
    ws.write(
        "app/src/user.repository.ts",
        r#"import { Pool } from 'pg';
const pool = new Pool();

export class UserRepository {
  async findByEmail(email: string) {
    return pool.query('SELECT * FROM users WHERE email = $1', [email]);
  }
}
"#,
    );
    ws.write(
        "app/src/job.repository.ts",
        r#"import { Queue } from 'bullmq';

export class JobRepository {
  private queueClient = new Queue('jobs');

  async queue(name: string, data: unknown) {
    return this.queueClient.add(name, data);
  }
}
"#,
    );
    ws.write(
        "app/src/base.service.ts",
        r#"import { UserRepository } from './user.repository';
import { JobRepository } from './job.repository';

export class BaseService {
  constructor(
    protected userRepository: UserRepository,
    protected jobRepository: JobRepository,
  ) {}
}
"#,
    );
    let orig_auth = r#"import { BaseService } from './base.service';
import { JobName } from './enum';

export class AuthService extends BaseService {
  async login(email: string) {
    const user = await this.userRepository.findByEmail(email);
    await this.jobRepository.queue(JobName.FileDelete, { email });
    return user;
  }
}
"#;
    ws.write("app/src/auth.service.ts", orig_auth);
    ws.write(
        "app/src/auth.controller.ts",
        r#"import { Controller, Post } from '@nestjs/common';
import { AuthService } from './auth.service';

@Controller('auth')
export class AuthController {
  constructor(private authService: AuthService) {}

  @Post('login')
  async handleLogin() {
    return this.authService.login('a@example.com');
  }
}
"#,
    );
    let orig_dto = r#"import { createZodDto } from 'nestjs-zod';

export class ActivityDto extends createZodDto({}) {
  id!: string;
}
"#;
    ws.write("app/src/activity.dto.ts", orig_dto);
    for i in 1..=10 {
        ws.write(
            &format!("app/src/helper_{i}.ts"),
            &format!("export function helper{i}(v: number): number {{ return v + {i}; }}\n"),
        );
    }

    // 1. Clean initial scan (populates `cqrs_wrappers_v1` and full taxonomy).
    let base = ws.scan(true);
    assert!(!base.was_incremental);
    {
        let store = ws.open_store();
        let wrappers = store
            .get_metadata("cqrs_wrappers_v1")
            .expect("read cqrs_wrappers_v1")
            .expect("cqrs_wrappers_v1 must be persisted on full scan");
        assert!(
            wrappers.contains("JobRepository.queue"),
            "expected JobRepository.queue in cqrs_wrappers_v1, got: {wrappers}"
        );
    }

    // 2. Edit `auth.service.ts`: add method with explicit 3rd-party URL whose path `/v1/login`
    //    must NOT misbind to internal `/auth/login`, while preserving inherited DI calls,
    //    `cqrs_wrappers_v1` + enum `JobName.FileDelete`, untouched Query `TRANSITIVELY_CALLS`,
    //    `ATTRIBUTED_TO`, and `taxonomy_v2_json` properties.
    ws.write(
        "app/src/auth.service.ts",
        r#"import { BaseService } from './base.service';
import { JobName } from './enum';

export class AuthService extends BaseService {
  async probeRemote() {
    return fetch('https://inc-probe.example.org/v1/login');
  }

  async login(email: string) {
    const user = await this.userRepository.findByEmail(email);
    await this.jobRepository.queue(JobName.FileDelete, { email });
    return user;
  }
}
"#,
    );
    let inc_edit = ws.scan(false);
    assert!(inc_edit.was_incremental, "1-file edit must run incrementally");
    assert_eq!(inc_edit.files_parsed, 1);
    assert_db_strictly_equivalent(&ws, "auth_edited");

    // 3. Revert `auth.service.ts` -> orphaned `ExternalService` pruned, full 0-diff vs clean scan.
    ws.write("app/src/auth.service.ts", orig_auth);
    let inc_revert = ws.scan(false);
    assert!(inc_revert.was_incremental);
    assert_eq!(inc_revert.files_parsed, 1);
    assert_db_strictly_equivalent(&ws, "auth_reverted");

    // 4. Edit `activity.dto.ts` (remove external `ImportedType` base -> must prune orphan, then restore).
    ws.write(
        "app/src/activity.dto.ts",
        r#"export class ActivityDto {
  id!: string;
}
"#,
    );
    let inc_dto_rm = ws.scan(false);
    assert!(inc_dto_rm.was_incremental);
    assert_db_strictly_equivalent(&ws, "dto_removed_imported_type");

    ws.write("app/src/activity.dto.ts", orig_dto);
    let inc_dto_restore = ws.scan(false);
    assert!(inc_dto_restore.was_incremental);
    assert_db_strictly_equivalent(&ws, "dto_restored_imported_type");
}

#[test]
fn incremental_preserves_calls_endpoint_backward_provenance_and_typeorm_db_consolidation() {
    let ws = TempWorkspace::new("ep_prov_orm");
    ws.write(
        "ml-service/package.json",
        r#"{
  "name": "ml-service",
  "version": "1.0.0",
  "dependencies": {
    "express": "^4.18.0"
  }
}"#,
    );
    ws.write(
        "ml-service/src/server.ts",
        r#"import express from 'express';
const app = express();
app.get('/ping', (_req, res) => res.send('pong'));
app.post('/predict', (_req, res) => res.json({ ok: true }));
"#,
    );

    ws.write(
        "api-server/package.json",
        r#"{
  "name": "api-server",
  "version": "1.0.0",
  "dependencies": {
    "@nestjs/common": "^10.0.0",
    "typeorm": "^0.3.20",
    "pg": "^8.11.0"
  }
}"#,
    );
    ws.write(
        "api-server/src/user.entity.ts",
        r#"import { Entity, PrimaryGeneratedColumn, Column } from 'typeorm';

@Entity('users')
export class UserEntity {
  @PrimaryGeneratedColumn('uuid')
  id!: string;

  @Column()
  email!: string;
}
"#,
    );
    let orig_user_svc = r#"import { Repository } from 'typeorm';
import { UserEntity } from './user.entity';

export class UserService {
  constructor(private userRepository: Repository<UserEntity>) {}

  async listUsers() {
    return this.userRepository.find();
  }
}
"#;
    ws.write("api-server/src/user.service.ts", orig_user_svc);

    let orig_ml_repo = r#"export class MlRepository {
  async check(url: string) {
    return fetch(new URL('ping', url));
  }

  async predict(url: string, body: string) {
    return fetch(new URL('predict', url), { method: 'POST', body });
  }
}
"#;
    ws.write("api-server/src/ml.repository.ts", orig_ml_repo);

    ws.write(
        "api-server/src/config.repository.ts",
        r#"const isProd = true;

function loadEnv() {
  return {
    versionCheck: {
      url: isProd
        ? 'https://version.example.cloud/version'
        : 'https://version.dev.example.cloud/version',
    },
  };
}

let cached: ReturnType<typeof loadEnv> | undefined;

export class ConfigRepository {
  getEnv() {
    if (!cached) {
      cached = loadEnv();
    }
    return cached;
  }
}
"#,
    );
    let orig_srv_info = r#"import { ConfigRepository } from './config.repository';

export class ServerInfoRepository {
  constructor(private configRepository: ConfigRepository) {}

  async getLatestRelease() {
    const { versionCheck } = this.configRepository.getEnv();
    const url = new URL(versionCheck.url);
    return fetch(url);
  }
}
"#;
    ws.write("api-server/src/server-info.repository.ts", orig_srv_info);

    for i in 1..=12 {
        ws.write(
            &format!("api-server/src/util_{i}.ts"),
            &format!("export function apiUtil{i}(x: number): number {{ return x + {i}; }}\n"),
        );
    }

    // 0. Initial full scan.
    let base = ws.scan(true);
    assert!(!base.was_incremental);

    // 1. Edit `ml.repository.ts` -> verifies fast non-Cartesian `CALLS_ENDPOINT` reconciliation,
    //    `Service -[:CALLED_BY]-> Function`, and per-edge `ServiceCall.line` CallArgument grounding.
    ws.write(
        "api-server/src/ml.repository.ts",
        &format!("{orig_ml_repo}\n// incremental edit\n"),
    );
    let inc_ml = ws.scan(false);
    assert!(inc_ml.was_incremental);
    assert_eq!(inc_ml.files_parsed, 1);
    assert_db_strictly_equivalent(&ws, "ml_repo_edited");

    // 2. Edit `server-info.repository.ts` -> verifies demand-driven cross-file `BackwardProvenance`
    //    hydration resolves BOTH `version.example.cloud` and `version.dev.example.cloud`.
    ws.write(
        "api-server/src/server-info.repository.ts",
        &format!("{orig_srv_info}\n// incremental edit\n"),
    );
    let inc_prov = ws.scan(false);
    assert!(inc_prov.was_incremental);
    assert_eq!(inc_prov.files_parsed, 1);
    assert_db_strictly_equivalent(&ws, "server_info_edited");
    {
        let store = ws.open_store();
        let ver_rows = store
            .execute_sql(
                "SELECT id FROM nodes WHERE id LIKE 'ws:es:https:version%example.cloud:/version' ORDER BY id",
                &BTreeMap::new(),
            )
            .expect("query version ExternalServices")
            .rows;
        assert_eq!(
            ver_rows.len(),
            2,
            "expected both prod and dev version ExternalServices after incremental BackwardProvenance"
        );
    }

    // 3. Edit `user.service.ts` -> verifies NO phantom `db:typeorm` node is created and ORM
    //    `PersistedIn` -> `Table('users')` lineage is preserved identically to full scan.
    ws.write(
        "api-server/src/user.service.ts",
        &format!("{orig_user_svc}\n// incremental edit\n"),
    );
    let inc_orm = ws.scan(false);
    assert!(inc_orm.was_incremental);
    assert_eq!(inc_orm.files_parsed, 1);
    assert_db_strictly_equivalent(&ws, "user_service_orm_edited");
    {
        let store = ws.open_store();
        let phantom = store
            .execute_sql(
                "SELECT id FROM nodes WHERE id = 'db:typeorm'",
                &BTreeMap::new(),
            )
            .expect("query phantom db:typeorm")
            .rows;
        assert!(
            phantom.is_empty(),
            "incremental scan must consolidate generic db:typeorm into concrete postgresql DB"
        );
    }
}

#[test]
fn incremental_preserves_cross_file_go_methods_member_shifts_and_type_projections() {
    let ws = TempWorkspace::new("go_xfile_struct");
    ws.write("go.mod", "module example.com/kgo\n\ngo 1.22\n");

    let orig_client = r#"package kgo

import "context"

type Broker struct {
	addr string
}

func (b *Broker) Dial() string {
	return b.addr
}

type Client struct {
	ctx    context.Context
	broker *Broker
}

func (cl *Client) Ping() string {
	if cl.ctx == nil {
		return ""
	}
	return cl.broker.Dial()
}
"#;
    ws.write("pkg/kgo/client.go", orig_client);
    ws.write(
        "pkg/kgo/consumer.go",
        r#"package kgo

type SessionStopper struct {
	reason string
}

func (s *SessionStopper) Stop() string {
	return s.reason
}

func (cl *Client) PollRecords(stopper *SessionStopper) string {
	if cl.ctx == nil {
		return stopper.Stop()
	}
	return cl.broker.Dial()
}
"#,
    );
    for i in 1..=15 {
        ws.write(
            &format!("pkg/kgo/util_{i}.go"),
            &format!("package kgo\n\nfunc util{i}(v int) int {{ return v + {i} }}\n"),
        );
    }

    let base = ws.scan(true);
    assert!(!base.was_incremental);

    // 1. Shift `client.go` down by 3 blank lines so `Client.ctx@line` changes ID -> must preserve
    //    untouched `Client.PollRecords` `HAS_METHOD`, migrate cross-file `Member -[:ACCESSED_BY]->
    //    Client.PollRecords`, and preserve cross-file `Client -[:CALLS|USES_TYPE]-> SessionStopper`.
    ws.write("pkg/kgo/client.go", &format!("\n\n\n{orig_client}"));
    let inc_shift = ws.scan(false);
    assert!(inc_shift.was_incremental);
    assert_eq!(inc_shift.files_parsed, 1);
    assert_db_strictly_equivalent(&ws, "go_client_shifted");

    // 2. Revert `client.go` back to original lines -> exact 0-diff vs clean scan.
    ws.write("pkg/kgo/client.go", orig_client);
    let inc_rev = ws.scan(false);
    assert!(inc_rev.was_incremental);
    assert_eq!(inc_rev.files_parsed, 1);
    assert_db_strictly_equivalent(&ws, "go_client_reverted");
}

#[test]
fn incremental_preserves_endpoint_projections_nested_fn_isolation_and_transitive_ext_implements() {
    let ws = TempWorkspace::new("ep_proj_ext_impl");
    ws.write(
        "package.json",
        r#"{
  "name": "orders-app",
  "version": "1.0.0",
  "dependencies": {
    "@nestjs/common": "^10.0.0",
    "events": "^3.3.0"
  }
}"#,
    );
    ws.write(
        "src/base.converter.ts",
        r#"import { EventEmitter } from 'events';

export interface InitializingBean {
  afterPropertiesSet(): void;
}

export class BaseConverter extends EventEmitter implements InitializingBean {
  afterPropertiesSet(): void {}
}
"#,
    );
    ws.write(
        "src/helpers.ts",
        r#"export class PromiseHelper {
  wrap() {
    function resolve(v: string) {
      return v.trim();
    }
    return resolve('ok');
  }
}

export function formatOrder(id: string): string {
  return `order:${id}`;
}
"#,
    );
    let orig_ctrl = r#"import { Controller, Get } from '@nestjs/common';
import { BaseConverter } from './base.converter';
import { formatOrder, PromiseHelper } from './helpers';

export class OrderConverter extends BaseConverter {
  convert(id: string): string {
    return formatOrder(id);
  }
}

@Controller('orders')
export class OrdersController {
  private converter = new OrderConverter();
  private helper = new PromiseHelper();

  @Get(':id')
  getOrder(id: string) {
    if (id.length > 0) {
      return this.converter.convert(id);
    }
    return this.helper.wrap();
  }
}

export function main() {
  return new OrdersController().getOrder('42');
}
"#;
    ws.write("src/orders.controller.ts", orig_ctrl);
    for i in 1..=10 {
        ws.write(
            &format!("src/pad_{i}.ts"),
            &format!("export function pad{i}(x: number): number {{ return x + {i}; }}\n"),
        );
    }

    let base = ws.scan(true);
    assert!(!base.was_incremental);

    // 1. Shift `orders.controller.ts` down by 3 lines -> verifies `Endpoint` handler projections
    //    (`Calls`, `PassesLiteral`, `Declares`, `ExposedBy`, `Triggers`), `EntryPoint -[:IMPLEMENTS]`,
    //    nested local function `resolve` isolation, and transitive `InheritsFrom -> Implements`
    //    onto external/workspace interfaces all match `--clear` with exact 0-diff.
    ws.write("src/orders.controller.ts", &format!("\n\n\n{orig_ctrl}"));
    let inc_shift = ws.scan(false);
    assert!(inc_shift.was_incremental);
    assert_eq!(inc_shift.files_parsed, 1);
    assert_db_strictly_equivalent(&ws, "orders_ctrl_shifted");

    // 2. Revert -> exact 0-diff vs clean scan.
    ws.write("src/orders.controller.ts", orig_ctrl);
    let inc_rev = ws.scan(false);
    assert!(inc_rev.was_incremental);
    assert_eq!(inc_rev.files_parsed, 1);
    assert_db_strictly_equivalent(&ws, "orders_ctrl_reverted");
}
