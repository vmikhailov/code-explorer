//! Tier-1 behavioral & regression test suites ported from `code-explorer-cs/cli/tests`:
//! - `OrmDataLineageTests`
//! - `FalsePositiveRegressionTests`
//! - `MultiLanguageHttpResolutionTests`
//! - `IgnoreAndVendorFilterTests`
//! - `IncrementalIndexingTests`

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::LazyLock;

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_abap::AbapPlatform;
use ce_parser_apple::ApplePlatform;
use ce_parser_beam::BeamPlatform;
use ce_parser_cobol::CobolPlatform;
use ce_parser_coldfusion::ColdfusionPlatform;
use ce_parser_common::CommonPlatform;
use ce_parser_cpp::CppPlatform;
use ce_parser_dart::DartPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_go::GoPlatform;
use ce_parser_haskell::HaskellPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_jvm::JvmPlatform;
use ce_parser_lua::LuaPlatform;
use ce_parser_ocaml::OcamlPlatform;
use ce_parser_perl::PerlPlatform;
use ce_parser_php::PhpPlatform;
use ce_parser_python::PythonPlatform;
use ce_parser_ruby::RubyPlatform;
use ce_parser_rust::RustPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_parser_zig::ZigPlatform;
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
    parsers.register_platform(&PythonPlatform);
    parsers.register_platform(&JvmPlatform);
    parsers.register_platform(&GoPlatform);
    parsers.register_platform(&RustPlatform);
    parsers.register_platform(&PhpPlatform);
    parsers.register_platform(&RubyPlatform);
    parsers.register_platform(&CppPlatform);
    parsers.register_platform(&ApplePlatform);
    parsers.register_platform(&DartPlatform);
    parsers.register_platform(&BeamPlatform);
    parsers.register_platform(&ZigPlatform);
    parsers.register_platform(&LuaPlatform);
    parsers.register_platform(&PerlPlatform);
    parsers.register_platform(&HaskellPlatform);
    parsers.register_platform(&OcamlPlatform);
    parsers.register_platform(&AbapPlatform);
    parsers.register_platform(&CobolPlatform);
    parsers.register_platform(&ColdfusionPlatform);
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
            "ce2_cs_port_{tag}_{}_{}",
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

    fn remove(&self, rel: &str) {
        let _ = std::fs::remove_file(self.root.join(rel));
    }

    fn scan(&self, clear: bool) -> GraphStore {
        let env = &*ENV;
        let mut opts = IndexOptions::new(&self.root, &self.db);
        opts.clear = clear;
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

fn query_strings(store: &GraphStore, cypher: &str) -> Vec<String> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect()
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

// ============================================================================
// 1. OrmDataLineageTests (EF Core, JPA/Hibernate, TypeORM)
// ============================================================================

#[test]
fn ported_orm_efcore_jpa_typeorm_tables_and_implemented_by() {
    let ws = TempWorkspace::new("orm_lineage");
    ws.write(
        "DotNetOrmApp/DotNetOrmApp.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="Npgsql.EntityFrameworkCore.PostgreSQL" Version="8.0.0" /></ItemGroup></Project>"#,
    );
    ws.write(
        "DotNetOrmApp/AppDbContext.cs",
        r#"
using System.ComponentModel.DataAnnotations.Schema;
using Microsoft.EntityFrameworkCore;

namespace DotNetOrmApp;

[Table("customers")]
public class Customer
{
    public int Id { get; set; }
    public string Name { get; set; }
}

public class AppDbContext : DbContext
{
    public DbSet<Customer> Customers { get; set; }
    public DbSet<OrderEntity> Orders { get; set; }
}

public class OrderEntity
{
    public int Id { get; set; }
    public decimal Amount { get; set; }
}

public class Invoice
{
    public int Id { get; set; }
    public string Number { get; set; }
}

public class InvoiceConfiguration : IEntityTypeConfiguration<Invoice>
{
    public void Configure(Microsoft.EntityFrameworkCore.Metadata.Builders.EntityTypeBuilder<Invoice> builder)
    {
        builder.ToTable("invoices");
    }
}
"#,
    );

    ws.write("JavaOrmApp/pom.xml", "<project></project>");
    ws.write(
        "JavaOrmApp/Account.java",
        r#"
package com.example.orm;

import jakarta.persistence.Entity;
import jakarta.persistence.Table;
import jakarta.persistence.Id;

@Entity
@Table(name = "jpa_accounts")
public class Account {
    @Id
    private Long id;
    private String accountNumber;
}
"#,
    );

    ws.write(
        "TsOrmApp/package.json",
        r#"{"name": "ts-orm-app", "dependencies": {"typeorm": "^0.3.0", "pg": "^8.11.0"}}"#,
    );
    ws.write(
        "TsOrmApp/Product.ts",
        r#"
import { Entity, PrimaryGeneratedColumn, Column } from 'typeorm';

@Entity('typeorm_products')
export class Product {
    @PrimaryGeneratedColumn()
    id: number;

    @Column()
    title: string;
}
"#,
    );

    let store = ws.scan(true);
    let tables: BTreeSet<String> = query_strings(&store, "MATCH (t:Table) RETURN t.name")
        .into_iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();

    assert!(
        tables.contains("customers") || tables.contains("orders"),
        "EF Core tables missing; got {tables:?}"
    );
    assert!(
        tables.contains("invoices"),
        "EF Core IEntityTypeConfiguration ToTable('invoices') missing; got {tables:?}"
    );
    assert!(
        tables.contains("jpa_accounts"),
        "JPA @Table(name='jpa_accounts') missing; got {tables:?}"
    );
    assert!(
        tables.contains("typeorm_products"),
        "TypeORM @Entity('typeorm_products') missing; got {tables:?}"
    );

    let impl_pairs: BTreeSet<(String, String)> = query_pairs(
        &store,
        "MATCH (t:Table)-[:IMPLEMENTED_BY]->(c:Type) RETURN lower(t.name), c.name",
    )
    .into_iter()
    .collect();

    assert!(
        impl_pairs.iter().any(|(_, c)| matches!(c.as_str(), "Customer" | "OrderEntity" | "Invoice")),
        "EF Core Table -[:IMPLEMENTED_BY]-> Type missing; got {impl_pairs:?}"
    );
    assert!(
        impl_pairs.contains(&("jpa_accounts".to_owned(), "Account".to_owned())),
        "JPA jpa_accounts -[:IMPLEMENTED_BY]-> Account missing; got {impl_pairs:?}"
    );
    assert!(
        impl_pairs.contains(&("typeorm_products".to_owned(), "Product".to_owned())),
        "TypeORM typeorm_products -[:IMPLEMENTED_BY]-> Product missing; got {impl_pairs:?}"
    );
}

// ============================================================================
// 2. FalsePositiveRegressionTests (NestJS @Query, Monorepo Roles, Headers)
// ============================================================================

#[test]
fn ported_fp_nest_query_param_decorator_does_not_create_endpoint() {
    let ws = TempWorkspace::new("fp_nest_query");
    ws.write(
        "NestApp/package.json",
        r#"{ "name": "nest-app", "dependencies": { "@nestjs/core": "10.0.0", "@nestjs/common": "10.0.0" } }"#,
    );
    ws.write(
        "NestApp/ai.controller.ts",
        r#"
import { Controller, Get, Query } from '@nestjs/common';

@Controller('ai')
export class AiController {
    @Get('providers')
    getAiProviders(@Query('mode') mode: string, @Query() filters?: Record<string, string>) {
        return [];
    }
}
"#,
    );

    let store = ws.scan(true);
    let eps = query_strings(&store, "MATCH (e:Endpoint) RETURN e.name");
    assert!(
        eps.iter().any(|n| n.contains("providers")),
        "expected @Get('providers') endpoint, got {eps:?}"
    );
    assert!(
        !eps.iter().any(|n| n.to_ascii_uppercase().starts_with("QUERY:")),
        "@Query('mode') parameter decorator must not create an Endpoint; got {eps:?}"
    );
}

#[test]
fn ported_fp_monorepo_roles_headers_and_test_entities() {
    let ws = TempWorkspace::new("fp_monorepo");
    ws.write(
        "package.json",
        r#"{ "name": "acme-monorepo", "private": true, "workspaces": ["packages/*"], "devDependencies": { "@nx/react": "20.0.0" } }"#,
    );
    ws.write("nx.json", "{}");
    ws.write(
        "packages/server/package.json",
        r#"{ "name": "acme-server", "scripts": { "start:prod": "node dist/main" }, "dependencies": { "@nestjs/core": "10.0.0", "@nestjs/common": "10.0.0", "react": "18.0.0", "react-dom": "18.0.0" } }"#,
    );
    ws.write("packages/server/nest-cli.json", "{}");
    ws.write(
        "packages/server/src/main.ts",
        "import { NestFactory } from '@nestjs/core';\nasync function bootstrap() { const app = await NestFactory.create({}); await app.listen(3000); }\nbootstrap();\n",
    );
    ws.write(
        "packages/smoke/package.json",
        r#"{ "name": "acme-e2e", "devDependencies": { "@playwright/test": "1.40.0" } }"#,
    );
    ws.write(
        "packages/smoke/tests/login.spec.ts",
        "import { test } from '@playwright/test';\ntest('login', async () => {});\n",
    );
    ws.write(
        "packages/server/src/entities/agent.entity.ts",
        "import { Entity, Column } from 'typeorm';\n@Entity({ name: 'agent', schema: 'core' })\nexport class AgentEntity { @Column() name: string; }\n",
    );
    ws.write(
        "packages/server/src/entities/agent.entity.spec.ts",
        "import { Entity } from 'typeorm';\n@Entity({ name: 'mock_test_entity', schema: 'core' })\nexport class MockTestEntity {}\n",
    );
    ws.write(
        "packages/server/src/controllers/header.controller.ts",
        "export class HeaderController {\n  checkHeader(request: any) {\n    const dest = request.get('Sec-Fetch-Dest');\n    const host = request.get('X-Forwarded-Host');\n    return { dest, host };\n  }\n}\n",
    );

    let store = ws.scan(true);
    let roles: BTreeMap<String, String> = query_pairs(
        &store,
        "MATCH (n) WHERE labels(n)[0] IN ['Service','App','Worker','CliTool','Library','TestSuite'] RETURN n.name, labels(n)[0]",
    )
    .into_iter()
    .collect();

    assert_eq!(
        roles.get("acme-server").map(String::as_str),
        Some("Service"),
        "NestJS server with server-side React must be Service, not App; got {roles:?}"
    );
    assert_eq!(
        roles.get("acme-e2e").map(String::as_str),
        Some("TestSuite"),
        "Playwright e2e package must be TestSuite; got {roles:?}"
    );
    assert_ne!(
        roles.get("acme-monorepo").map(String::as_str),
        Some("Service"),
        "workspace root must not be Service; got {roles:?}"
    );

    let ext_svcs = query_strings(&store, "MATCH (e:ExternalService) RETURN e.name");
    assert!(
        !ext_svcs.iter().any(|n| n.contains("Sec-Fetch") || n.contains("X-Forwarded")),
        "request.get(HTTP header) must not fabricate ExternalService; got {ext_svcs:?}"
    );

    let tables: BTreeSet<String> = query_strings(&store, "MATCH (t:Table) RETURN lower(t.name)")
        .into_iter()
        .collect();
    assert!(tables.contains("agent"), "real entity table 'agent' missing; got {tables:?}");
    assert!(
        !tables.contains("mock_test_entity"),
        "test entity 'mock_test_entity' must be excluded; got {tables:?}"
    );
}

// ============================================================================
// 3. MultiLanguageHttpResolutionTests (Python, Go, Java, C#)
// ============================================================================

#[test]
fn ported_http_python_requests_httpx_and_telegram() {
    let ws = TempWorkspace::new("http_python");
    ws.write("requirements.txt", "requests>=2.31.0\nhttpx>=0.27.0\n");
    ws.write(
        "client.py",
        r#"
import requests
import httpx

def get_bundle(bundle_id):
    return requests.get(f"http://bundle-service/api/v1/bundles/{bundle_id}")

def fetch_items():
    return httpx.get("http://catalog-service/api/v1/items")

async def send_alert(client, token, admin_id, text):
    await client.post(
        f"https://api.telegram.org/bot{token}/sendMessage",
        json={"chat_id": admin_id, "text": text}
    )
"#,
    );

    let store = ws.scan(true);
    let svcs: Vec<String> = query_strings(&store, "MATCH (e:ExternalService) RETURN lower(e.name)");
    assert!(
        svcs.iter().any(|s| s.contains("bundle-service")),
        "expected bundle-service from requests.get f-string; got {svcs:?}"
    );
    assert!(
        svcs.iter().any(|s| s.contains("catalog-service")),
        "expected catalog-service from httpx.get; got {svcs:?}"
    );
    assert!(
        svcs.iter().any(|s| s.contains("api.telegram.org")),
        "expected api.telegram.org from client.post; got {svcs:?}"
    );
}

#[test]
fn ported_http_go_new_request_with_context() {
    let ws = TempWorkspace::new("http_go");
    ws.write("go.mod", "module example.com/client\n\ngo 1.22\n");
    ws.write(
        "client.go",
        r#"
package client

import (
    "context"
    "net/http"
)

func FetchUsers(ctx context.Context) (*http.Response, error) {
    req, err := http.NewRequestWithContext(ctx, "GET", "http://user-service/api/v1/users", nil)
    if err != nil { return nil, err }
    client := &http.Client{}
    return client.Do(req)
}
"#,
    );

    let store = ws.scan(true);
    let svcs = query_strings(&store, "MATCH (e:ExternalService) RETURN lower(e.name)");
    assert!(
        svcs.iter().any(|s| s.contains("user-service")),
        "expected user-service from http.NewRequestWithContext; got {svcs:?}"
    );
}

#[test]
fn ported_http_java_feign_and_rest_template() {
    let ws = TempWorkspace::new("http_java");
    ws.write(
        "pom.xml",
        r#"<project><artifactId>java-client</artifactId><dependencies><dependency><groupId>org.springframework.cloud</groupId><artifactId>spring-cloud-starter-openfeign</artifactId></dependency><dependency><groupId>org.springframework.boot</groupId><artifactId>spring-boot-starter-web</artifactId></dependency></dependencies></project>"#,
    );
    ws.write(
        "src/main/java/com/example/BundleClient.java",
        r#"
package com.example;
import org.springframework.cloud.openfeign.FeignClient;
import org.springframework.web.bind.annotation.GetMapping;

@FeignClient(name = "bundle-service", path = "/api/bundles")
public interface BundleClient {
    @GetMapping("/{id}")
    String getBundle(String id);
}
"#,
    );
    ws.write(
        "src/main/java/com/example/OrderClient.java",
        r#"
package com.example;
import org.springframework.web.client.RestTemplate;

public class OrderClient {
    private RestTemplate restTemplate;
    public String getOrder(String id) {
        return restTemplate.getForObject("http://order-service/api/v1/orders/" + id, String.class);
    }
}
"#,
    );

    let store = ws.scan(true);
    let svcs = query_strings(&store, "MATCH (e:ExternalService) RETURN lower(e.name)");
    assert!(
        svcs.iter().any(|s| s.contains("bundle-service")),
        "expected bundle-service from @FeignClient; got {svcs:?}"
    );
    assert!(
        svcs.iter().any(|s| s.contains("order-service")),
        "expected order-service from RestTemplate; got {svcs:?}"
    );
}

#[test]
fn ported_http_csharp_circular_variable_assignment_does_not_stack_overflow() {
    let ws = TempWorkspace::new("http_cs_cycle");
    ws.write(
        "CycleApp.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net9.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "CycleClient.cs",
        r#"
using System.Net.Http;
using System.Threading.Tasks;

public class CycleClient
{
    public async Task ExecuteAsync(HttpClient client)
    {
        var a = b;
        var b = a;
        await client.GetAsync(a);
    }
}
"#,
    );

    let store = ws.scan(true);
    let fns = query_strings(&store, "MATCH (f:Function) RETURN f.name");
    assert!(
        fns.iter().any(|f| f == "ExecuteAsync"),
        "scan should complete without stack overflow and index ExecuteAsync; got {fns:?}"
    );
}

// ============================================================================
// 4. IgnoreAndVendorFilterTests (.gitignore negation, nested ignore, packages/)
// ============================================================================

#[test]
fn ported_ignore_gitignore_negation_and_monorepo_packages_preserved() {
    let ws = TempWorkspace::new("ignore_filter");
    ws.write(".gitignore", "ignored_dir/\n*.tmp.ts\n!important.tmp.ts\n");
    ws.write("package.json", r#"{"name": "mono", "workspaces": ["packages/*"]}"#);
    ws.write("ignored_dir/skip.ts", "export function skipped() {}\n");
    ws.write("drop.tmp.ts", "export function dropped() {}\n");
    ws.write("important.tmp.ts", "export function keptByNegation() {}\n");
    ws.write("packages/core/package.json", r#"{"name": "@mono/core"}"#);
    ws.write("packages/core/src/index.ts", "export function monorepoPkgFn() {}\n");
    ws.write("src/test_env.js", "export function testEnvHelper() {}\n");
    ws.write("src/test_calculation.ts", "export function testCalculation() {}\n");

    let store = ws.scan(true);
    let files: BTreeSet<String> = query_strings(&store, "MATCH (f:File) RETURN lower(f.name)")
        .into_iter()
        .collect();

    assert!(!files.contains("skip.ts"), "ignored_dir/skip.ts must be excluded; got {files:?}");
    assert!(!files.contains("drop.tmp.ts"), "*.tmp.ts must be excluded; got {files:?}");
    assert!(
        files.contains("important.tmp.ts"),
        "!important.tmp.ts negation must re-include file; got {files:?}"
    );
    assert!(
        files.contains("index.ts"),
        "monorepo packages/core/src/index.ts must not be excluded; got {files:?}"
    );
    assert!(
        files.contains("test_env.js") && files.contains("test_calculation.ts"),
        "test_env.js and test_calculation.ts must be indexed; got {files:?}"
    );
}

// ============================================================================
// 5. IncrementalIndexingTests (added, modified, deleted, noop rescan)
// ============================================================================

#[test]
fn ported_incremental_added_modified_deleted_and_noop() {
    let ws = TempWorkspace::new("incremental");
    ws.write("package.json", r#"{"name": "inc-app", "version": "1.0.0"}"#);
    ws.write(
        "src/math.ts",
        "export function add(a: number, b: number) { return a + b; }\nexport function legacyFn() { return 1; }\n",
    );
    ws.write("src/to_delete.ts", "export function ephemeralFn() { return 42; }\n");

    // 1. Initial full scan
    {
        let store = ws.scan(true);
        let fns: BTreeSet<String> = query_strings(&store, "MATCH (f:Function) RETURN f.name")
            .into_iter()
            .collect();
        assert!(fns.contains("add") && fns.contains("legacyFn") && fns.contains("ephemeralFn"));
    }

    // 2. No-op incremental scan preserves graph
    {
        let store = ws.scan(false);
        let fns: BTreeSet<String> = query_strings(&store, "MATCH (f:Function) RETURN f.name")
            .into_iter()
            .collect();
        assert!(fns.contains("add") && fns.contains("legacyFn") && fns.contains("ephemeralFn"));
    }

    // 3. Edit existing file, add new file, delete old file -> incremental rescan
    ws.write(
        "src/math.ts",
        "export function add(a: number, b: number) { return multiply(a, b); }\nexport function multiply(a: number, b: number) { return a * b; }\n",
    );
    ws.write("src/new_file.ts", "export function brandNewFn() { return 99; }\n");
    ws.remove("src/to_delete.ts");

    {
        let store = ws.scan(false);
        let fns: BTreeSet<String> = query_strings(&store, "MATCH (f:Function) RETURN f.name")
            .into_iter()
            .collect();
        assert!(fns.contains("add"), "kept function 'add' missing");
        assert!(fns.contains("multiply"), "newly added function 'multiply' missing");
        assert!(fns.contains("brandNewFn"), "newly added file function 'brandNewFn' missing");
        assert!(!fns.contains("legacyFn"), "removed function 'legacyFn' stayed stale in graph!");
        assert!(!fns.contains("ephemeralFn"), "deleted file function 'ephemeralFn' stayed stale in graph!");

        let calls = query_pairs(
            &store,
            "MATCH (a:Function {name: 'add'})-[:CALLS]->(b:Function) RETURN a.name, b.name",
        );
        assert!(
            calls.contains(&("add".to_owned(), "multiply".to_owned())),
            "expected newly added call add -> multiply; got {calls:?}"
        );
    }
}
