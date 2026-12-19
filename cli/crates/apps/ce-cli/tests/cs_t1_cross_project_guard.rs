//! Port of `CrossProjectResolutionGuardTests.cs` (10 behavioral tests).
//!
//! Tests cross-project symbol resolution guards:
//! - Unresolved / external-type-bound receivers never fall back to bare method names across projects.
//! - Nested services/modules project ownership resolution.
//! - Endpoint TRIGGERS prefers same-project method over foreign project with same name.
//! - Domain categorization preserves exact kebab-case service name (`bundle-scheduler`).
//! - Private method visibility (same class + partial class vs other class).
//! - File-private / non-exported function visibility within same file vs other files.
//! - Cross-project call reachability (respects project dependencies + disambiguates by imported namespace).
//! - Local variable type bindings do not leak across unrelated files.
//! - Partial type unification across sibling partial files.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_http_server::topology::build_domain_architecture;
use ce_indexing::{IndexOptions, IndexerV2, OwnershipIndex, ResolvedProject, SemanticsRegistry};
use ce_ontology::NodeKind;
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_sdk::{ParserId, ParserRegistry};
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
            "ce2_t1_cpguard_{tag}_{}_{}",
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

#[test]
fn unresolved_receiver_method_call_does_not_bind_to_foreign_project_function() {
    let ws = TempWorkspace::new("unresolved_recv");
    ws.write("services/bundle-update-adapter/package.json", r#"{"name": "bundle-update-adapter"}"#);
    ws.write(
        "services/bundle-update-adapter/src/shared/api/api.service.ts",
        r#"
export function get(id: string) {
    return { id };
}
"#,
    );
    ws.write("services/fe/package.json", r#"{"name": "fe"}"#);
    ws.write(
        "services/fe/src/app/common-api.service.ts",
        r#"
export class CommonApiService {
    private http: any;
    stream() {
        return this.http.get('/bundles');
    }
}
"#,
    );
    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (f1:Function {name: 'stream'})-[:CALLS]->(f2:Function) RETURN f1.name, f2.name",
    );
    assert!(
        !calls.iter().any(|(_, to)| to == "get"),
        "unresolved receiver this.http.get must never bind to foreign project's 'get', got: {calls:?}"
    );
}

#[test]
fn external_type_bound_receiver_method_call_does_not_fallback_to_bare_method_name() {
    let ws = TempWorkspace::new("ext_type_recv");
    ws.write("bundle-update-adapter/package.json", r#"{"name": "bundle-update-adapter"}"#);
    ws.write(
        "bundle-update-adapter/src/shared/api/api.service.ts",
        "export function get(key: string) { return key; }\n",
    );
    ws.write(
        "fe/package.json",
        r#"{"name": "fe", "dependencies": {"@angular/common": "^17.0.0"}}"#,
    );
    ws.write(
        "fe/src/app/shared/services/storage.service.ts",
        "export function get(key: string) { return key; }\n",
    );
    ws.write(
        "fe/src/app/common-api.service.ts",
        r#"
import { inject } from '@angular/core';
import { HttpClient } from '@angular/common/http';

export class CommonApiService {
    private http = inject(HttpClient);
    stream() {
        return this.http.get('/bundles');
    }
}
"#,
    );
    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (f1:Function {name: 'stream'})-[:CALLS]->(f2:Function) RETURN f1.name, f2.name",
    );
    assert!(
        !calls.iter().any(|(_, to)| to == "get"),
        "receiver bound to external HttpClient must not strip receiver and bind to unrelated 'get', got: {calls:?}"
    );
}

#[test]
fn extract_project_name_handles_workspace_relative_paths_with_nested_services_and_modules_folders() {
    let make = |name: &str, rel_dir: &str| ResolvedProject {
        id: format!("ws:project:{rel_dir}:"),
        name: name.to_owned(),
        rel_dir: rel_dir.to_owned(),
        manifest_path: format!("{rel_dir}/package.json"),
        ecosystem: "npm".to_owned(),
        project_type: "typescript".to_owned(),
        role: NodeKind::Service,
        is_test: false,
        is_aggregator: false,
        parser_id: ParserId("js.package_json"),
        package_name: Some(name.to_owned()),
        package_version: None,
        target_framework: None,
        packages: Vec::new(),
        produced_packages: Vec::new(),
        graph_node: None,
        syntax_node: None,
        semantic_node: None,
    };

    let idx = OwnershipIndex::build(vec![
        make("fe", "fe"),
        make("bundle-update-adapter", "bundle-update-adapter"),
        make("bff", "bff"),
        make("fe-nested", "src/services/fe"),
        make("library", "libs/library"),
    ]);

    assert_eq!(
        idx.owner_of("fe/src/app/shared/services/api.service.ts").expect("fe").1.name,
        "fe"
    );
    assert_eq!(
        idx.owner_of("bundle-update-adapter/src/shared/services/api.service.ts")
            .expect("adapter")
            .1
            .name,
        "bundle-update-adapter"
    );
    assert_eq!(
        idx.owner_of("bff/src/modules/bundles/bundles.controller.ts").expect("bff").1.name,
        "bff"
    );
    assert_eq!(
        idx.owner_of("src/services/fe/src/app/shared/services/auth/auth.service.ts")
            .expect("nested fe")
            .1
            .name,
        "fe-nested"
    );
    assert_eq!(
        idx.owner_of("libs/library/src/index.ts").expect("library").1.name,
        "library"
    );
}

#[test]
fn triggers_reference_binds_to_same_project_method_not_foreign_project_with_same_name() {
    let ws = TempWorkspace::new("triggers_same_proj");
    ws.write("services/bundle-update-adapter/package.json", r#"{"name": "bundle-update-adapter"}"#);
    ws.write(
        "services/bundle-update-adapter/src/modules/bundles-cache/bundles-cache.service.ts",
        r#"
export function getBundles() {
    return ['cached'];
}
"#,
    );
    ws.write("services/bff/package.json", r#"{"name": "bff"}"#);
    ws.write(
        "services/bff/src/modules/bundles/bundles.controller.ts",
        r#"
import { Controller, Get } from '@nestjs/common';
@Controller('bundles')
export class BundlesController {
    @Get()
    getBundles() {
        return ['live'];
    }
}
"#,
    );
    let store = ws.scan();
    let empty = BTreeMap::new();
    let triggers: Vec<(String, String)> = store
        .execute_cypher(
            "MATCH (ep:Endpoint)-[:TRIGGERS]->(fn:Function) RETURN ep.route, fn.file_path",
            &empty,
        )
        .expect("query TRIGGERS")
        .rows
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1])))
        .collect();
    assert!(
        triggers
            .iter()
            .any(|(route, fp)| route.contains("/bundles") && fp.contains("services/bff/")),
        "endpoint in bff must trigger bff's getBundles, got: {triggers:?}"
    );
    assert!(
        !triggers
            .iter()
            .any(|(_, fp)| fp.contains("bundle-update-adapter")),
        "endpoint in bff must NOT trigger bundle-update-adapter's getBundles, got: {triggers:?}"
    );
}

#[test]
fn categorize_bounded_context_preserves_exact_service_name_does_not_convert_to_title_case() {
    let ws = TempWorkspace::new("domain_exact_name");
    {
        let store = GraphStore::open(&ws.db).expect("open writable store");
        let proj_k = NodeKind::Project.id();
        store
            .seed_test_sql(&format!(
                "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
                  (1, 'ws:p:bundle-scheduler:', {proj_k}, 'bundle-scheduler', 'services/bundle-scheduler', 'services/bundle-scheduler', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}'));"
            ))
            .expect("seed bundle-scheduler");
    }
    let store = GraphStore::open_read_only(&ws.db).expect("open read-only");
    let arch = build_domain_architecture(&store, &ws.root, true)
        .expect("build_domain_architecture");
    assert!(
        arch.nodes.iter().any(|e| e.display_name == "bundle-scheduler"),
        "Bounded context display_name must preserve exact 'bundle-scheduler' without TitleCase conversion, got: {:?}",
        arch.nodes.iter().map(|e| &e.display_name).collect::<Vec<_>>()
    );
}

#[test]
fn private_method_is_visible_within_same_class_and_partial_class_but_blocked_from_other_class() {
    let ws = TempWorkspace::new("private_visibility");
    ws.write("OrderService/OrderService.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write(
        "OrderService/Services/OrderProcessor.Part1.cs",
        r#"
namespace OrderService.Services;
public partial class OrderProcessor
{
    private void CalculateTax() {}
    public void Process()
    {
        CalculateTax();
    }
}
public class AuditLogger
{
    public void Log()
    {
        CalculateTax();
    }
}
"#,
    );
    ws.write(
        "OrderService/Services/OrderProcessor.Part2.cs",
        r#"
namespace OrderService.Services;
public partial class OrderProcessor
{
    public void ProcessBatch()
    {
        CalculateTax();
    }
}
"#,
    );
    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (f1:Function)-[:CALLS]->(f2:Function {name: 'CalculateTax'}) RETURN f1.name, f2.name",
    );
    let callers: Vec<&str> = calls.iter().map(|(c, _)| c.as_str()).collect();
    assert!(
        callers.iter().any(|c| c.ends_with("Process")),
        "same class Process must link to private CalculateTax, got: {callers:?}"
    );
    assert!(
        callers.iter().any(|c| c.ends_with("ProcessBatch")),
        "partial class ProcessBatch must link to private CalculateTax, got: {callers:?}"
    );
    assert!(
        !callers.iter().any(|c| c.ends_with("Log")),
        "AuditLogger.Log must NOT link to OrderProcessor's private CalculateTax, got: {callers:?}"
    );
}

#[test]
fn file_private_function_is_visible_within_same_file_but_blocked_from_other_files_without_import() {
    let ws = TempWorkspace::new("file_private_fn");
    ws.write("web/package.json", r#"{"name": "web"}"#);
    ws.write(
        "web/src/utils/format.ts",
        r#"
function sanitizeInternal(s: string) {
    return s.trim();
}
export function formatTitle(s: string) {
    return sanitizeInternal(s);
}
"#,
    );
    ws.write(
        "web/src/pages/home.ts",
        r#"
declare function sanitizeInternal(s: string): string;
export function renderHome(s: string) {
    return sanitizeInternal(s);
}
"#,
    );
    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (f1:Function)-[:CALLS]->(f2:Function {name: 'sanitizeInternal'}) RETURN f1.name, f2.name",
    );
    let callers: Vec<&str> = calls.iter().map(|(c, _)| c.as_str()).collect();
    assert!(
        callers.contains(&"formatTitle"),
        "same-file formatTitle must link to file-private sanitizeInternal, got: {callers:?}"
    );
    assert!(
        !callers.contains(&"renderHome"),
        "other-file renderHome without import must NOT link to file-private sanitizeInternal, got: {callers:?}"
    );
}

#[test]
fn cross_project_call_respects_project_dependency_reachability_and_disambiguates_by_imported_namespace() {
    let ws = TempWorkspace::new("reachability_ns");
    ws.write("BillingContracts/BillingContracts.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write(
        "BillingContracts/BillingHelper.cs",
        r#"
namespace Company.Billing;
public static class BillingHelper
{
    public static void ValidatePayload() {}
}
"#,
    );
    ws.write("ShippingContracts/ShippingContracts.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write(
        "ShippingContracts/ShippingHelper.cs",
        r#"
namespace Company.Shipping;
public static class ShippingHelper
{
    public static void ValidatePayload() {}
}
"#,
    );
    ws.write(
        "IsolatedAdmin/IsolatedAdmin.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><ProjectReference Include="..\BillingContracts\BillingContracts.csproj" /></ItemGroup></Project>"#,
    );
    ws.write(
        "IsolatedAdmin/AdminSecret.cs",
        r#"
namespace Company.Admin;
public static class AdminSecret
{
    public static void RunInternalAudit() {}
}
"#,
    );
    ws.write(
        "OrderApi/OrderApi.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <ItemGroup>
    <ProjectReference Include="..\BillingContracts\BillingContracts.csproj" />
    <ProjectReference Include="..\ShippingContracts\ShippingContracts.csproj" />
  </ItemGroup>
</Project>"#,
    );
    ws.write(
        "OrderApi/Controllers/OrderController.cs",
        r#"
using Company.Shipping;
namespace OrderApi.Controllers;
public class OrderController
{
    public void Create()
    {
        ShippingHelper.ValidatePayload();
        AdminSecret.RunInternalAudit();
    }
}
"#,
    );
    let store = ws.scan();
    let empty = BTreeMap::new();
    let calls: Vec<(String, String)> = store
        .execute_cypher(
            "MATCH (f1:Function)-[:CALLS]->(f2:Function) WHERE f1.name ENDS WITH 'Create' RETURN f2.name, f2.file_path",
            &empty,
        )
        .expect("query OrderController.Create calls")
        .rows
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1])))
        .collect();

    assert!(
        calls
            .iter()
            .any(|(n, fp)| n.ends_with("ValidatePayload") && fp.contains("ShippingContracts")),
        "should disambiguate ValidatePayload via Company.Shipping to ShippingContracts, got: {calls:?}"
    );
    assert!(
        !calls.iter().any(|(_, fp)| fp.contains("BillingContracts")),
        "should not bind ValidatePayload to BillingContracts when Company.Shipping is imported, got: {calls:?}"
    );
    assert!(
        !calls
            .iter()
            .any(|(n, _)| n.ends_with("RunInternalAudit")),
        "OrderApi does not depend on IsolatedAdmin, so RunInternalAudit must be unreachable, got: {calls:?}"
    );
}

#[test]
fn global_bindings_lookup_does_not_leak_local_variable_type_across_unrelated_files() {
    let ws = TempWorkspace::new("no_local_var_leak");
    ws.write("ServiceA/ServiceA.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write(
        "ServiceA/WorkerA.cs",
        r#"
public class SpecialClient
{
    public void Send() {}
}
public class WorkerA
{
    public void MethodA()
    {
        SpecialClient client = new SpecialClient();
        client.Send();
    }
}
"#,
    );
    ws.write(
        "ServiceA/WorkerB.cs",
        r#"
public class WorkerB
{
    public void MethodB(dynamic client)
    {
        client.Send();
    }
}
"#,
    );
    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (f1:Function)-[:CALLS]->(f2:Function) WHERE f2.name ENDS WITH 'Send' RETURN f1.name, f2.name",
    );
    assert!(
        !calls.iter().any(|(from, _)| from.ends_with("MethodB")),
        "local variable 'client' binding in WorkerA.MethodA must not leak into WorkerB.MethodB, got: {calls:?}"
    );
}

#[test]
fn partial_type_unification_cross_registers_methods_across_sibling_partial_files() {
    let ws = TempWorkspace::new("partial_unify");
    ws.write("Analysis/Analysis.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write(
        "Analysis/Layer5Analyzer.cs",
        r#"
namespace CodeExplorer.Analysis;
public partial class Layer5Analyzer
{
    public void Start() {}
}
"#,
    );
    ws.write(
        "Analysis/Layer5Analyzer.Messaging.cs",
        r#"
namespace CodeExplorer.Analysis;
public partial class Layer5Analyzer
{
    internal void ResolveCalls() {}
}
"#,
    );
    ws.write(
        "Analysis/PipelineRunner.cs",
        r#"
namespace CodeExplorer.Analysis;
public class PipelineRunner
{
    public void Run(Layer5Analyzer analyzer)
    {
        analyzer.ResolveCalls();
    }
}
"#,
    );
    let store = ws.scan();
    let calls = query_pairs(
        &store,
        "MATCH (f1:Function)-[:CALLS]->(f2:Function) WHERE f1.name ENDS WITH 'Run' RETURN f1.name, f2.name",
    );
    assert!(
        calls.iter().any(|(_, to)| to.ends_with("ResolveCalls")),
        "partial type declarations in same project/namespace should unify member lookup so Run -> ResolveCalls resolves, got: {calls:?}"
    );
}
