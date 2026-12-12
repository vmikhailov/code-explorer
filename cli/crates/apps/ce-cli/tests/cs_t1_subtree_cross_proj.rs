//! Port of `SubtreeScanCrossProjectTests.cs` (4 behavioral tests).
//!
//! Tests incremental/subtree scans across multiple projects:
//! 1. Subtree scan preserves cross-project `CALLS`, `CALLS_ENDPOINT`, and `TRANSITIVELY_CALLS`.
//! 2. Sequential subtree scans (`ProjectA`, `ProjectB`, `ProjectC`) resolve polymorphic `IMPLEMENTS` -> `CALLS`.
//! 3. Client scanned first, server scanned later in subtree resolves `CALLS_ENDPOINT`.
//! 4. Code update in `Consumer.cs` + incremental rescan resolves new calls without losing existing calls.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_storage::GraphStore;

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&InfraPlatform);
    parsers.register_platform(&DotnetPlatform);
    parsers.register_platform(&JsPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    SharedEnv { parsers, semantics }
});

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "ce2_t1_subtree_{tag}_{}_{}",
            std::process::id(),
            id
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

    fn scan_dir(&self, target: &Path, clear: bool) -> GraphStore {
        let env = &*ENV;
        let mut opts = IndexOptions::new(target, &self.db);
        opts.clear = clear;
        IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .unwrap_or_else(|e| panic!("scan failed for {}: {e}", target.display()));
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

fn i64_cell(val: &serde_json::Value) -> i64 {
    val.as_i64().unwrap_or(0)
}

fn query_count(store: &GraphStore, cypher: &str) -> i64 {
    let empty = BTreeMap::new();
    let res = store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"));
    res.rows.first().map(|r| i64_cell(&r[0])).unwrap_or(0)
}

#[test]
fn test_subtree_scan_resolves_external_method_calls_and_late_binding() {
    let ws = TempWorkspace::new("ext_calls_lb");
    ws.write("ProjectA/ProjectA.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write(
        "ProjectA/OrderService.cs",
        r#"
namespace Services;
public class OrderService {
    public void ProcessOrder() {}
}
"#,
    );

    ws.write("ProjectB/package.json", "{}");
    ws.write(
        "ProjectB/server.ts",
        r#"
import { Controller, Post } from '@nestjs/common';
@Controller('orders')
export class OrdersController {
    @Post('charge')
    async charge() {}
}
"#,
    );

    ws.write("ProjectC/ProjectC.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write(
        "ProjectC/OrderConsumer.cs",
        r#"
using System.Net.Http;
using Services;
public class OrderConsumer {
    public void Run(OrderService service) {
        service.ProcessOrder();
        var client = new HttpClient();
        client.GetAsync("http://localhost:8085/api/orders/charge");
    }
}
"#,
    );

    // 1. Full scan
    let store_full = ws.scan_dir(&ws.root, true);
    let calls_full = query_count(
        &store_full,
        "MATCH (f1:Function)-[:CALLS]->(f2:Function) WHERE f2.name ENDS WITH 'ProcessOrder' RETURN count(f1)",
    );
    assert_eq!(calls_full, 1, "full scan should resolve CALLS -> ProcessOrder");

    let lb_full = query_count(
        &store_full,
        "MATCH (es:ExternalService)-[:CALLS_ENDPOINT]->(ep:Endpoint) RETURN count(es)",
    );
    assert_eq!(lb_full, 1, "full scan should resolve CALLS_ENDPOINT");
    drop(store_full);

    // 2. Subtree scan ONLY ProjectC (incremental scan into existing DB)
    let store_sub = ws.scan_dir(&ws.root.join("ProjectC"), false);
    let calls_sub = query_count(
        &store_sub,
        "MATCH (f1:Function)-[:CALLS]->(f2:Function) WHERE f2.name ENDS WITH 'ProcessOrder' RETURN count(f1)",
    );
    assert_eq!(
        calls_sub, 1,
        "subtree scan of ProjectC must preserve cross-project CALLS -> ProcessOrder"
    );

    let lb_sub = query_count(
        &store_sub,
        "MATCH (es:ExternalService)-[:CALLS_ENDPOINT]->(ep:Endpoint) RETURN count(es)",
    );
    assert_eq!(
        lb_sub, 1,
        "subtree scan of ProjectC must preserve late-binding CALLS_ENDPOINT"
    );

    let tc_sub = query_count(
        &store_sub,
        "MATCH ()-[r:TRANSITIVELY_CALLS]->() RETURN count(r)",
    );
    assert!(
        tc_sub >= 1,
        "subtree scan must preserve TRANSITIVELY_CALLS across workspace"
    );
}

#[test]
fn test_subtree_scan_resolves_polymorphic_interface_implementations() {
    let ws = TempWorkspace::new("poly_impl");
    ws.write("ProjectA/ProjectA.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write(
        "ProjectA/IPaymentGateway.cs",
        r#"
namespace Domain;
public interface IPaymentGateway {
    void Pay();
}
"#,
    );

    ws.write("ProjectB/ProjectB.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write(
        "ProjectB/StripeGateway.cs",
        r#"
using Domain;
namespace Infrastructure;
public class StripeGateway : IPaymentGateway {
    public void Pay() {}
}
"#,
    );

    ws.write("ProjectC/ProjectC.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write(
        "ProjectC/CheckoutService.cs",
        r#"
using Domain;
namespace Application;
public class CheckoutService {
    public void Checkout(IPaymentGateway gateway) {
        gateway.Pay();
    }
}
"#,
    );

    let store_a = ws.scan_dir(&ws.root.join("ProjectA"), true);
    drop(store_a);
    let store_ab = ws.scan_dir(&ws.root.join("ProjectB"), false);
    let impl_cnt = query_count(
        &store_ab,
        "MATCH (t:Type {name: 'StripeGateway'})-[:IMPLEMENTS]->(i:Type {name: 'IPaymentGateway'}) RETURN count(t)",
    );
    assert_eq!(impl_cnt, 1, "StripeGateway -[:IMPLEMENTS]-> IPaymentGateway must exist after scanning A then B");
    drop(store_ab);

    let store_abc = ws.scan_dir(&ws.root.join("ProjectC"), false);
    let empty = BTreeMap::new();
    let targets: Vec<String> = store_abc
        .execute_cypher(
            "MATCH (f1:Function)-[:CALLS]->(f2:Function) WHERE f1.name ENDS WITH 'Checkout' RETURN f2.name",
            &empty,
        )
        .expect("query Checkout calls")
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect();
    assert!(
        targets.iter().any(|t| t.ends_with("Pay")),
        "CheckoutService.Checkout must resolve polymorphic CALLS to StripeGateway.Pay, got: {targets:?}"
    );
}

#[test]
fn test_subtree_scan_server_scanned_after_client_binds_late_endpoint() {
    let ws = TempWorkspace::new("server_after_client");
    ws.write("ClientProj/ClientProj.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write(
        "ClientProj/WebClient.cs",
        r#"
using System.Net.Http;
public class WebClient {
    public void FetchData() {
        var client = new HttpClient();
        client.GetAsync("http://localhost:9090/api/v1/products");
    }
}
"#,
    );

    ws.write("ServerProj/package.json", "{}");
    ws.write(
        "ServerProj/products.controller.ts",
        r#"
import { Controller, Get } from '@nestjs/common';
@Controller('api/v1/products')
export class ProductsController {
    @Get()
    async getProducts() {}
}
"#,
    );

    let store_client = ws.scan_dir(&ws.root.join("ClientProj"), true);
    assert_eq!(query_count(&store_client, "MATCH (ep:Endpoint) RETURN count(ep)"), 0);
    assert_eq!(query_count(&store_client, "MATCH ()-[r:CALLS_ENDPOINT]->() RETURN count(r)"), 0);
    drop(store_client);

    let store_after = ws.scan_dir(&ws.root.join("ServerProj"), false);
    let lb_after = query_count(
        &store_after,
        "MATCH (es:ExternalService)-[:CALLS_ENDPOINT]->(ep:Endpoint) RETURN count(es)",
    );
    assert_eq!(
        lb_after, 1,
        "scanning ServerProj incrementally after ClientProj must bind CALLS_ENDPOINT"
    );
}

#[test]
fn test_subtree_scan_code_update_resolves_new_calls_without_breaking_existing() {
    let ws = TempWorkspace::new("code_update");
    ws.write("ServiceProject/ServiceProject.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write(
        "ServiceProject/Worker.cs",
        r#"
namespace Core;
public class Worker {
    public void TaskOne() {}
    public void TaskTwo() {}
}
"#,
    );

    ws.write("ConsumerProject/ConsumerProject.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write(
        "ConsumerProject/Consumer.cs",
        r#"
using Core;
public class Consumer {
    public void Execute(Worker worker) {
        worker.TaskOne();
    }
}
"#,
    );

    let store_v1 = ws.scan_dir(&ws.root, true);
    let calls_v1 = query_count(
        &store_v1,
        "MATCH (c:Function)-[:CALLS]->(w:Function) WHERE c.name ENDS WITH 'Execute' RETURN count(w)",
    );
    assert_eq!(calls_v1, 1);
    drop(store_v1);

    ws.write(
        "ConsumerProject/Consumer.cs",
        r#"
using Core;
public class Consumer {
    public void Execute(Worker worker) {
        worker.TaskOne();
        worker.TaskTwo();
    }
}
"#,
    );

    let store_v2 = ws.scan_dir(&ws.root.join("ConsumerProject"), false);
    let empty = BTreeMap::new();
    let called: Vec<String> = store_v2
        .execute_cypher(
            "MATCH (c:Function)-[:CALLS]->(w:Function) WHERE c.name ENDS WITH 'Execute' RETURN w.name",
            &empty,
        )
        .expect("query Execute calls v2")
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect();
    assert!(called.iter().any(|n| n.ends_with("TaskOne")), "got: {called:?}");
    assert!(called.iter().any(|n| n.ends_with("TaskTwo")), "got: {called:?}");
}
