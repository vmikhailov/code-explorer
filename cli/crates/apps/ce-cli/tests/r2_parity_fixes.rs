//! Regression tests for R2 Parity Fixes (M1a, M1b, M1c):
//! - M1a (`cs-clean-architecture`): `Microsoft.NET.Sdk.Web` (`Microsoft.AspNetCore.App`) stays `Service` when referenced by `AppHost`.
//! - M1b (`cs-amantinband-clean-arch`): Primary-ctor `AppDbContext _dbContext` + direct `DbContext.{Add,AddAsync,Remove,RemoveRange,Update}` resolve arg 0 entity -> `DbSet` `Table:Reminders`.
//! - M1c (`cs-carter`): Interpolated routes `$"{basePath}/directors/{{id:int}}"` resolve `basePath` and unescape `{{`/`}}` -> `{`/`}`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_sdk::{ParseContext as SdkParseContext, ParserRegistry};
use ce_semantics::dotnet::DotnetSemantics;
use ce_semantics::{
    SemanticFileContext, SemanticsRegistry as CeSemanticsRegistry, parse_file_via_uast,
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
        let base = std::env::temp_dir().join(format!(
            "ce2_r2_parity_{tag}_{}_{}",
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

struct TempDbFile {
    path: PathBuf,
}

impl TempDbFile {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "ce2_r2_real_{tag}_{}_{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        Self { path }
    }
}

impl Drop for TempDbFile {
    fn drop(&mut self) {
        for suf in ["", "-wal", "-shm"] {
            let p = PathBuf::from(format!("{}{suf}", self.path.display()));
            let _ = std::fs::remove_file(p);
        }
    }
}

fn scan_repo_to_temp(repo_dir: &Path, tag: &str) -> (TempDbFile, GraphStore) {
    let env = &*ENV;
    let tmp = TempDbFile::new(tag);
    let mut opts = IndexOptions::new(repo_dir, &tmp.path);
    opts.clear = true;
    IndexerV2::new(&env.parsers, &env.semantics)
        .scan(&opts)
        .unwrap_or_else(|e| panic!("scan failed for {}: {e}", repo_dir.display()));
    let store = GraphStore::open_read_only(&tmp.path).expect("open db");
    (tmp, store)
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
// M1a: cs-clean-architecture — Web.csproj with Aspire AppHost stays Service
// ============================================================================

#[test]
fn m1a_aspnet_web_sdk_referenced_by_apphost_stays_service() {
    let ws = TempWorkspace::new("m1a_web_apphost");
    ws.write(
        "src/Domain/Domain.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <AssemblyName>CleanArchitecture.Domain</AssemblyName>
  </PropertyGroup>
</Project>"#,
    );
    ws.write(
        "src/Domain/TodoItem.cs",
        "namespace CleanArchitecture.Domain;\npublic class TodoItem { public int Id { get; set; } }\n",
    );
    ws.write(
        "src/Web/Web.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web">
  <PropertyGroup>
    <AssemblyName>CleanArchitecture.Web</AssemblyName>
  </PropertyGroup>
  <ItemGroup>
    <ProjectReference Include="..\Domain\Domain.csproj" />
  </ItemGroup>
</Project>"#,
    );
    ws.write(
        "src/Web/Program.cs",
        r#"var builder = WebApplication.CreateBuilder(args);
var app = builder.Build();
app.MapOpenApi();
app.MapEndpoints();
app.Run();
"#,
    );
    ws.write(
        "src/AppHost/AppHost.csproj",
        r#"<Project Sdk="Aspire.AppHost.Sdk/13.6.5">
  <PropertyGroup>
    <OutputType>Exe</OutputType>
    <AssemblyName>CleanArchitecture.AppHost</AssemblyName>
  </PropertyGroup>
  <ItemGroup>
    <ProjectReference Include="..\Web\Web.csproj" />
  </ItemGroup>
</Project>"#,
    );
    ws.write(
        "src/AppHost/Program.cs",
        "var builder = DistributedApplication.CreateBuilder(args);\nbuilder.Build().Run();\n",
    );

    let store = ws.scan();
    let roles: BTreeMap<String, String> = query_pairs(
        &store,
        "MATCH (n) WHERE labels(n)[0] IN ['Service','App','Worker','CliTool','Library','TestSuite'] RETURN lower(n.name), labels(n)[0]",
    )
    .into_iter()
    .collect();

    assert_eq!(
        roles.get("cleanarchitecture.web").map(String::as_str),
        Some("Service"),
        "Web.csproj with Sdk=Microsoft.NET.Sdk.Web referenced by AppHost must be Service; got {roles:?}"
    );
    assert_eq!(
        roles.get("cleanarchitecture.domain").map(String::as_str),
        Some("Library"),
        "Domain.csproj class library must remain Library; got {roles:?}"
    );
}

#[test]
fn m1a_real_repo_cs_clean_architecture_web_is_service() {
    let repo = Path::new(r"D:\Work\ce-repos-archive\csharp\cs-clean-architecture");
    if !repo.is_dir() {
        return;
    }
    let (_tmp, store) = scan_repo_to_temp(repo, "cs_clean_architecture");
    let roles: BTreeMap<String, String> = query_pairs(
        &store,
        "MATCH (n) WHERE labels(n)[0] IN ['Service','App','Worker','CliTool','Library','TestSuite'] RETURN lower(n.name), labels(n)[0]",
    )
    .into_iter()
    .collect();
    assert_eq!(
        roles.get("web").map(String::as_str),
        Some("Service"),
        "cs-clean-architecture `web` must be Service; got {roles:?}"
    );
}

// ============================================================================
// M1b: cs-amantinband-clean-arch — Primary Ctor + Direct DbContext Entity Ops
// ============================================================================

#[test]
fn m1b_primary_ctor_dbcontext_direct_entity_ops_write_to_dbset_table() {
    let ws = TempWorkspace::new("m1b_ef_direct");
    ws.write(
        "src/Domain/Domain.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#,
    );
    ws.write(
        "src/Domain/Reminder.cs",
        r#"using System;
namespace CleanArchitecture.Domain.Reminders;
public class Reminder
{
    public Guid Id { get; set; }
    public string Text { get; set; } = string.Empty;
}
"#,
    );
    ws.write(
        "src/Domain/Customer.cs",
        r#"using System.ComponentModel.DataAnnotations.Schema;
namespace CleanArchitecture.Domain.Customers;
[Table("customers")]
public class Customer
{
    public int Id { get; set; }
    public string Name { get; set; } = string.Empty;
}
"#,
    );
    ws.write(
        "src/Infrastructure/Infrastructure.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <ItemGroup>
    <ProjectReference Include="..\Domain\Domain.csproj" />
    <PackageReference Include="Microsoft.EntityFrameworkCore" Version="8.0.0" />
  </ItemGroup>
</Project>"#,
    );
    ws.write(
        "src/Infrastructure/AppDbContext.cs",
        r#"using CleanArchitecture.Domain.Customers;
using CleanArchitecture.Domain.Reminders;
using Microsoft.EntityFrameworkCore;

namespace CleanArchitecture.Infrastructure.Common;

public class AppDbContext(DbContextOptions options) : DbContext(options)
{
    public DbSet<Reminder> Reminders { get; set; } = null!;
    public DbSet<Customer> Customers { get; set; } = null!;
}
"#,
    );
    ws.write(
        "src/Infrastructure/RemindersRepository.cs",
        r#"using System;
using System.Collections.Generic;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using CleanArchitecture.Domain.Reminders;
using CleanArchitecture.Infrastructure.Common;
using Microsoft.EntityFrameworkCore;

namespace CleanArchitecture.Infrastructure.Reminders.Persistence;

public class RemindersRepository(AppDbContext _dbContext)
{
    public async Task AddAsync(Reminder reminder, CancellationToken cancellationToken)
    {
        await _dbContext.AddAsync(reminder, cancellationToken);
        await _dbContext.SaveChangesAsync(cancellationToken);
    }

    public async Task<Reminder?> GetByIdAsync(Guid reminderId, CancellationToken cancellationToken)
    {
        return await _dbContext.Reminders.FindAsync(reminderId, cancellationToken);
    }

    public async Task RemoveAsync(Reminder reminder, CancellationToken cancellationToken)
    {
        _dbContext.Remove(reminder);
        await _dbContext.SaveChangesAsync(cancellationToken);
    }

    public async Task RemoveRangeAsync(List<Reminder> reminders, CancellationToken cancellationToken)
    {
        _dbContext.RemoveRange(reminders, cancellationToken);
        await _dbContext.SaveChangesAsync(cancellationToken);
    }

    public async Task UpdateAsync(Reminder reminder, CancellationToken cancellationToken)
    {
        _dbContext.Update(reminder);
        await _dbContext.SaveChangesAsync(cancellationToken);
    }

    public async Task AddCustomerAsync(Customer customer, CancellationToken cancellationToken)
    {
        await _dbContext.AddAsync(customer, cancellationToken);
    }
}
"#,
    );

    let store = ws.scan();
    let writes: BTreeSet<(String, String)> = query_pairs(
        &store,
        "MATCH (f:Function)-[:WRITES_TO]->(t:Table) RETURN f.name, t.name",
    )
    .into_iter()
    .collect();
    let reads: BTreeSet<(String, String)> = query_pairs(
        &store,
        "MATCH (f:Function)-[:READS_FROM]->(t:Table) RETURN f.name, t.name",
    )
    .into_iter()
    .collect();

    for method in ["AddAsync", "RemoveAsync", "RemoveRangeAsync", "UpdateAsync"] {
        assert!(
            writes.contains(&(method.to_owned(), "Reminders".to_owned())),
            "expected ({method})-[:WRITES_TO]->(Table:Reminders); got writes={writes:?}"
        );
    }
    assert!(
        reads.contains(&("GetByIdAsync".to_owned(), "Reminders".to_owned())),
        "expected (GetByIdAsync)-[:READS_FROM]->(Table:Reminders); got reads={reads:?}"
    );
    assert!(
        writes.contains(&("AddCustomerAsync".to_owned(), "customers".to_owned()))
            || writes.contains(&("AddCustomerAsync".to_owned(), "Customers".to_owned())),
        "expected AddCustomerAsync to write to customers/Customers; got writes={writes:?}"
    );
}

#[test]
fn m1b_uast_extractor_emits_primary_ctor_member_types_and_dbcontext_writes() {
    let mut sdk = ParserRegistry::new();
    sdk.register_platform(&CommonPlatform);
    sdk.register_platform(&DotnetPlatform);
    let mut sem_reg = CeSemanticsRegistry::new();
    sem_reg.register_platform(&DotnetSemantics);

    let src = r#"
using System.Collections.Generic;
using System.Threading.Tasks;
using Microsoft.EntityFrameworkCore;

namespace Acme;

public class Reminder { public int Id { get; set; } }
public class AppDbContext(DbContextOptions options) : DbContext(options)
{
    public DbSet<Reminder> Reminders { get; set; } = null!;
}

public class RemindersRepository(AppDbContext _dbContext)
{
    public async Task AddAsync(Reminder reminder)
    {
        await _dbContext.AddAsync(reminder);
    }
    public void RemoveRange(List<Reminder> reminders)
    {
        _dbContext.RemoveRange(reminders);
    }
}
"#;
    let parser = sdk.get_for_path("src/Repo.cs").expect("csharp parser");
    let sem = sem_reg.get_or_default(parser.id());
    let parse_ctx = SdkParseContext::new("src/Repo.cs", src).with_registry(&sdk);
    let sem_ctx = SemanticFileContext::new("src/Repo.cs", src);
    let parsed = parse_file_via_uast(parser.as_ref(), sem.as_ref(), &parse_ctx, &sem_ctx)
        .expect("parse via uast");

    assert!(
        parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name == "Reminders"),
        "expected Table:Reminders in single-file UAST extraction"
    );
    assert!(
        parsed
            .edges
            .iter()
            .any(|e| e.kind == RelationshipKind::WritesTo),
        "expected WRITES_TO edge from primary-ctor _dbContext.AddAsync/RemoveRange"
    );
}

#[test]
fn m1b_real_repo_cs_amantinband_clean_arch_writes_to_reminders() {
    let repo = Path::new(r"D:\Work\ce-repos-archive\csharp\cs-amantinband-clean-arch");
    if !repo.is_dir() {
        return;
    }
    let (_tmp, store) = scan_repo_to_temp(repo, "cs_amantinband_clean_arch");
    let writes: BTreeSet<(String, String)> = query_pairs(
        &store,
        "MATCH (f:Function)-[:WRITES_TO]->(t:Table) RETURN f.name, t.name",
    )
    .into_iter()
    .collect();

    for method in ["AddAsync", "RemoveAsync", "RemoveRangeAsync", "UpdateAsync"] {
        assert!(
            writes.contains(&(method.to_owned(), "Reminders".to_owned())),
            "cs-amantinband-clean-arch missing ({method})-[:WRITES_TO]->(Table:Reminders); got {writes:?}"
        );
    }
}

// ============================================================================
// M1c: cs-carter — Interpolated Routes `$"{basePath}/directors/{{id:int}}"`
// ============================================================================

#[test]
fn m1c_carter_interpolated_routes_and_escaped_braces_extract_all_endpoints() {
    let ws = TempWorkspace::new("m1c_carter_routes");
    ws.write(
        "CarterSample.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web">
  <ItemGroup>
    <PackageReference Include="Carter" Version="8.0.0" />
  </ItemGroup>
</Project>"#,
    );
    ws.write(
        "FunctionalProgrammingModule.cs",
        r#"using Carter;
using Microsoft.AspNetCore.Routing;

namespace CarterSample.Features.FunctionalProgramming;

public class FunctionalProgrammingModule : ICarterModule
{
    public void AddRoutes(IEndpointRouteBuilder app)
    {
        var basePath = "/functional";

        app.MapGet($"{basePath}/directors", () => "list");
        app.MapGet($"{basePath}/directors/{{id:int}}", (int id) => "get");
        app.MapPost($"{basePath}/directors", () => "post");
        app.MapPut($"{basePath}/directors/{{id:int}}", (int id) => "put");
        app.MapDelete($"{basePath}/directors/{{id:int}}", (int id) => "del");
    }
}
"#,
    );

    let store = ws.scan();
    let endpoints: BTreeSet<String> = query_strings(&store, "MATCH (e:Endpoint) RETURN e.name")
        .into_iter()
        .collect();

    for expected in [
        "GET:/functional/directors",
        "GET:/functional/directors/{id:int}",
        "POST:/functional/directors",
        "PUT:/functional/directors/{id:int}",
        "DELETE:/functional/directors/{id:int}",
    ] {
        assert!(
            endpoints.contains(expected),
            "missing Endpoint `{expected}`; got {endpoints:?}"
        );
    }

    // Also verify single-file `parse_file_via_uast` resolves interpolated routes identically.
    let mut sdk = ParserRegistry::new();
    sdk.register_platform(&CommonPlatform);
    sdk.register_platform(&DotnetPlatform);
    let mut sem_reg = CeSemanticsRegistry::new();
    sem_reg.register_platform(&DotnetSemantics);
    let src = std::fs::read_to_string(ws.root.join("FunctionalProgrammingModule.cs"))
        .expect("read module");
    let parser = sdk
        .get_for_path("FunctionalProgrammingModule.cs")
        .expect("csharp parser");
    let sem = sem_reg.get_or_default(parser.id());
    let parse_ctx = SdkParseContext::new("FunctionalProgrammingModule.cs", &src).with_registry(&sdk);
    let mut sem_ctx = SemanticFileContext::new("FunctionalProgrammingModule.cs", &src);
    sem_ctx.project_name = Some("CarterSample");
    let parsed = parse_file_via_uast(parser.as_ref(), sem.as_ref(), &parse_ctx, &sem_ctx)
        .expect("parse via uast");
    let uast_eps: BTreeSet<String> = parsed
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Endpoint)
        .map(|n| n.name.clone())
        .collect();
    for expected in [
        "GET:/functional/directors",
        "GET:/functional/directors/{id:int}",
        "POST:/functional/directors",
        "PUT:/functional/directors/{id:int}",
        "DELETE:/functional/directors/{id:int}",
    ] {
        assert!(
            uast_eps.contains(expected),
            "parse_file_via_uast missing `{expected}`; got {uast_eps:?}"
        );
    }
}

#[test]
fn m1c_real_repo_cs_carter_extracts_all_five_functional_routes() {
    let repo = Path::new(r"D:\Work\ce-repos-archive\csharp\cs-carter");
    if !repo.is_dir() {
        return;
    }
    let (_tmp, store) = scan_repo_to_temp(repo, "cs_carter");
    let endpoints: BTreeSet<String> = query_strings(&store, "MATCH (e:Endpoint) RETURN e.name")
        .into_iter()
        .collect();

    for expected in [
        "GET:/functional/directors",
        "GET:/functional/directors/{id:int}",
        "POST:/functional/directors",
        "PUT:/functional/directors/{id:int}",
        "DELETE:/functional/directors/{id:int}",
    ] {
        assert!(
            endpoints.contains(expected),
            "cs-carter missing Endpoint `{expected}`; got {endpoints:?}"
        );
    }
}
