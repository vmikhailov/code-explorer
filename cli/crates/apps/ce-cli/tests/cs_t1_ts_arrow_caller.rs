//! Ported from `TsArrowCallerAttributionTests.cs` (all 3 methods).
//!
//! Verifies that arrow functions assigned to object-literal properties (`loader: () => ...`,
//! `stream: () => ...`) or class fields (`load = (id) => ...`) are attributed to a `Function`
//! caller (not directly to the enclosing `Type`), while plain callback arguments (`ids.map(...)`)
//! remain attributed to the enclosing `Function`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_common::CommonPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_storage::GraphStore;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&JsPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    SharedEnv { parsers, semantics }
});

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "ce2_t1_arrow_{tag}_{}_{}",
            std::process::id(),
            seq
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

fn query_triples(store: &GraphStore, cypher: &str) -> Vec<(String, String, String)> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1]), str_cell(&r[2])))
        .collect()
}

const CODE_CALLERS_CYPHER: &str = "MATCH (caller)-[:SERVICE_CALL]->(es:ExternalService) WHERE NOT labels(caller)[0] IN ['Service','App','Worker','CliTool','Library','SharedLibrary','TestSuite','Project'] RETURN labels(caller)[0], caller.name, coalesce(es.target, es.name)";

#[test]
fn angular_rx_resource_loader_arrow_is_attributed_to_function() {
    let ws = TempWorkspace::new("rx_resource");
    ws.write(
        "package.json",
        r#"{"name": "tracker-app", "dependencies": {"@angular/core": "19.0.0"}}"#,
    );
    ws.write(
        "tracker-api.service.ts",
        r#"
import { Injectable, inject } from '@angular/core';
import { HttpClient } from '@angular/common/http';
import { rxResource } from '@angular/core/rxjs-interop';

@Injectable({ providedIn: 'root' })
export class TrackerApiService {
  private http = inject(HttpClient);

  public plansResource = rxResource({
    loader: () => this.http.get<any[]>(`https://bff.example.com/cpm-stats`),
  });

  public partnerTbsResource = rxResource({
    stream: () => this.http.get<any[]>(`https://bff.example.com/cpm-stats/click-types-partner`),
  });
}
"#,
    );

    let store = ws.scan();
    let callers = query_triples(&store, CODE_CALLERS_CYPHER);

    assert_eq!(
        callers.len(),
        2,
        "expected 2 ExternalService calls from rxResource loader/stream arrows; got {callers:?}"
    );
    for (label, name, target) in &callers {
        assert_eq!(
            label, "Function",
            "call to {target} must belong to a Function, got {label}:{name}"
        );
    }
    let fn_names: Vec<&str> = callers.iter().map(|(_, n, _)| n.as_str()).collect();
    assert!(
        fn_names.iter().any(|n| n.contains("loader")),
        "expected loader arrow function caller; got {fn_names:?}"
    );
    assert!(
        fn_names.iter().any(|n| n.contains("stream")),
        "expected stream arrow function caller; got {fn_names:?}"
    );
}

#[test]
fn class_field_arrow_is_named_after_field_not_after_its_parameter() {
    let ws = TempWorkspace::new("class_field_arrow");
    ws.write(
        "package.json",
        r#"{"name": "store-app", "dependencies": {"@angular/common": "19.0.0"}}"#,
    );
    ws.write(
        "store.ts",
        r#"
import { HttpClient } from '@angular/common/http';

export class Store {
  constructor(private http: HttpClient) {}

  load = (id: string) => this.http.get(`https://api.example.com/items/${id}`);
}
"#,
    );

    let store = ws.scan();
    let callers = query_triples(&store, CODE_CALLERS_CYPHER);

    assert_eq!(callers.len(), 1, "expected 1 ExternalService call; got {callers:?}");
    assert_eq!(callers[0].0, "Function", "caller must be Function; got {:?}", callers[0]);
    assert_eq!(
        callers[0].1, "load",
        "class field arrow must be named 'load', not after parameter 'id'; got {:?}",
        callers[0]
    );
}

#[test]
fn callback_argument_stays_anonymous() {
    let ws = TempWorkspace::new("callback_anon");
    ws.write(
        "package.json",
        r#"{"name": "svc-app", "dependencies": {"@angular/common": "19.0.0"}}"#,
    );
    ws.write(
        "svc.ts",
        r#"
import { HttpClient } from '@angular/common/http';

export class Svc {
  constructor(private http: HttpClient) {}

  loadAll(ids: string[]) {
    return ids.map(id => this.http.get(`https://api.example.com/items/${id}`));
  }
}
"#,
    );

    let store = ws.scan();
    let callers = query_triples(&store, CODE_CALLERS_CYPHER);

    assert_eq!(callers.len(), 1, "expected 1 ExternalService call; got {callers:?}");
    assert_eq!(callers[0].0, "Function", "caller must be Function; got {:?}", callers[0]);
    assert_eq!(
        callers[0].1, "loadAll",
        "callback arrow inside ids.map(...) must stay anonymous and attribute to loadAll; got {:?}",
        callers[0]
    );
}
