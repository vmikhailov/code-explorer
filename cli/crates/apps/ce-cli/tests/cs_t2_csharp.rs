//! Tier-2 C# parser & semantic tests ported from `CSharpParserTests.cs` (5 tests).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ce_analysis::{AnalysisService, OutputFormat, format_report};
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_sdk::{ParseContext as SdkParseContext, ParserRegistry};
use ce_semantics::dotnet::DotnetSemantics;
use ce_semantics::{
    SemanticFileContext, SemanticsRegistry as CeSemanticsRegistry, parse_file_via_uast,
};
use ce_storage::GraphStore;

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
    ce_sem: CeSemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&DotnetPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    let mut ce_sem = CeSemanticsRegistry::new();
    ce_sem.register_platform(&DotnetSemantics);
    SharedEnv {
        parsers,
        semantics,
        ce_sem,
    }
});

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let base = std::env::temp_dir().join(format!(
            "ce2_cs_t2_csharp_{tag}_{}_{}",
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
            "ce2_cs_t2_csharp_db_{tag}_{}_{}.db",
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

fn scan_dir_to_temp(dir: &Path, tag: &str) -> (TempDbFile, GraphStore) {
    let env = &*ENV;
    let tmp = TempDbFile::new(tag);
    let mut opts = IndexOptions::new(dir, &tmp.path);
    opts.clear = true;
    IndexerV2::new(&env.parsers, &env.semantics)
        .scan(&opts)
        .unwrap_or_else(|e| panic!("scan failed for {}: {e}", dir.display()));
    let store = GraphStore::open_read_only(&tmp.path).expect("open db");
    (tmp, store)
}

fn sample_projects_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .expect("cli root")
        .join("tests")
        .join("SampleProjects")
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

fn parse_cs_file(rel_path: &str, code: &str) -> ce_semantics::ParsedFile {
    let env = &*ENV;
    let parser = env
        .parsers
        .get_for_path(rel_path)
        .expect("csharp file parser");
    let ctx = SdkParseContext::new(rel_path, code).with_registry(&env.parsers);
    let sem_ctx = SemanticFileContext::new(rel_path, code);
    let cs_sem = env.ce_sem.get_or_default(parser.id());
    parse_file_via_uast(parser.as_ref(), cs_sem.as_ref(), &ctx, &sem_ctx).expect("parse cs via uast")
}

#[test]
fn csharp_legacy_framework_lib_parses_packages_config_and_produces_package() {
    let dir = sample_projects_root().join("csharp").join("legacy-framework-lib");
    assert!(dir.exists(), "missing sample project: {}", dir.display());
    let (_tmp, store) = scan_dir_to_temp(&dir, "legacy_lib");

    let deps = query_pairs(
        &store,
        "MATCH (p:Project)-[:DEPENDS_ON]->(pkg:Package) RETURN pkg.name, pkg.version",
    );
    assert!(
        deps.iter()
            .any(|(n, v)| n == "Newtonsoft.Json" && v == "13.0.3"),
        "Expected Newtonsoft.Json 13.0.3 in DEPENDS_ON packages, got: {deps:?}"
    );

    let produced = query_pairs(
        &store,
        "MATCH (p:Project)-[:PRODUCES]->(pkg:Package) RETURN p.name, pkg.name",
    );
    assert!(
        produced.iter().any(|(_, pkg)| pkg == "LegacyLib"),
        "Expected produced package LegacyLib, got: {produced:?}"
    );
}

#[test]
fn csharp_legacy_framework_web_parses_packages_config_dependencies() {
    let dir = sample_projects_root().join("csharp").join("legacy-framework-web");
    assert!(dir.exists(), "missing sample project: {}", dir.display());
    let (_tmp, store) = scan_dir_to_temp(&dir, "legacy_web");

    let deps = query_pairs(
        &store,
        "MATCH (p:Project)-[:DEPENDS_ON]->(pkg:Package) RETURN pkg.name, pkg.version",
    );
    assert!(
        deps.iter()
            .any(|(n, v)| n == "Microsoft.AspNet.WebApi.Core" && v == "5.2.9"),
        "Expected Microsoft.AspNet.WebApi.Core 5.2.9, got: {deps:?}"
    );
    assert!(
        deps.iter()
            .any(|(n, v)| n == "Newtonsoft.Json" && v == "13.0.3"),
        "Expected Newtonsoft.Json 13.0.3, got: {deps:?}"
    );
}

#[test]
fn csharp_extracts_attributes_on_types_methods_and_members() {
    let code = r#"using Microsoft.AspNetCore.Mvc;
using System.ComponentModel.DataAnnotations;

namespace SampleApp.Controllers;

[Admin, Route("api/users")]
public class UsersController : Controller
{
    [Required]
    public string DefaultRole { get; set; } = "User";

    [HttpPost, ValidateAntiForgeryToken]
    public IActionResult Delete(string id) => Ok();
}
"#;

    let parsed = parse_cs_file("UsersController.cs", code);
    let type_node = parsed
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Type && n.name == "UsersController")
        .expect("UsersController type node");
    let attrs_text = |n: &ce_semantics::ExtractedNode| -> String {
        match n.prop("attributes") {
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(serde_json::Value::Array(arr)) => arr
                .iter()
                .filter_map(|v| v.as_str())
                .collect::<Vec<_>>()
                .join(","),
            _ => String::new(),
        }
    };
    let type_attrs = attrs_text(type_node);
    assert!(
        type_attrs.contains("Admin") && type_attrs.contains("Route"),
        "Expected Admin and Route on UsersController, got: {type_attrs:?}"
    );

    let member_node = parsed
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Member && n.name == "DefaultRole")
        .expect("DefaultRole member node");
    let member_attrs = attrs_text(member_node);
    assert!(
        member_attrs.contains("Required"),
        "Expected Required on DefaultRole, got: {member_attrs:?}"
    );

    let fn_node = parsed
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Function && n.name == "Delete")
        .expect("Delete function node");
    let fn_attrs = attrs_text(fn_node);
    assert!(
        fn_attrs.contains("HttpPost") && fn_attrs.contains("ValidateAntiForgeryToken"),
        "Expected HttpPost and ValidateAntiForgeryToken on Delete, got: {fn_attrs:?}"
    );
}

#[test]
fn csharp_strips_generic_arguments_from_member_call_and_detects_extension_receiver_type() {
    let code = r#"using System.Threading.Tasks;
using YesSql;
using Microsoft.AspNetCore.Authorization;

namespace SampleApp.Security;

public static class AuthorizationExtensions
{
    public static Task<bool> AuthorizeAsync(this IAuthorizationService service, object user)
        => Task.FromResult(true);
}

public class UserService
{
    private readonly ISession _session;

    public UserService(ISession session)
    {
        _session = session;
    }

    public void Search(IServiceProvider sp)
    {
        _session.Query<User, UserIndex>();
        var cm = sp.GetRequiredService<IContentManager>();
    }
}
"#;

    let parsed = parse_cs_file("UserService.cs", code);
    let ext_fn = parsed
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Function && n.name == "AuthorizeAsync")
        .expect("AuthorizeAsync function");
    assert_eq!(
        ext_fn.prop("is_extension").and_then(|v| v.as_bool()),
        Some(true),
        "AuthorizeAsync should be marked as extension method: {:?}",
        ext_fn.properties
    );
    assert!(
        parsed.unresolved_refs.iter().any(|r| {
            r.from_id == ext_fn.id
                && r.kind == RelationshipKind::UsesType
                && r.target_name == "IAuthorizationService"
        }),
        "AuthorizeAsync should reference IAuthorizationService extension receiver type: {:?}",
        parsed.unresolved_refs
    );

    let search_fn = parsed
        .nodes
        .iter()
        .find(|n| n.kind == NodeKind::Function && n.name == "Search")
        .expect("Search function");
    assert!(
        parsed.unresolved_refs.iter().any(|r| {
            r.from_id == search_fn.id
                && r.kind == RelationshipKind::Calls
                && r.target_name == "Query"
                && r.qualifier.as_deref() == Some("_session")
        }),
        "Expected stripped generic call Query on receiver _session, refs: {:?}",
        parsed.unresolved_refs
    );
    assert!(
        parsed
            .var_bindings
            .iter()
            .any(|(var, ty)| var == "cm" && ty == "IContentManager"),
        "Expected var binding cm -> IContentManager, got: {:?}",
        parsed.var_bindings
    );
}

#[test]
fn csharp_parameter_types_and_member_of_type_appear_in_analyze_code_impact() {
    let ws = TempWorkspace::new("impact");
    ws.write(
        "Sample.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
  </PropertyGroup>
</Project>
"#,
    );
    ws.write(
        "SharedContext.cs",
        r#"namespace SampleApp;

public class SharedContext
{
    public string RootPath { get; set; } = "";
}
"#,
    );
    ws.write(
        "Consumers.cs",
        r#"using System.Collections.Generic;

namespace SampleApp;

public class HolderService
{
    private readonly SharedContext _context;

    public HolderService(SharedContext context)
    {
        _context = context;
    }
}

public static class ReaderHelper
{
    public static string ReadRoot(SharedContext ctx, int retries, string fallback)
        => ctx.RootPath ?? fallback;

    public static int CountAll(IReadOnlyList<SharedContext> items)
        => items.Count;
}
"#,
    );

    let store = ws.scan();
    let svc = AnalysisService::new(&store);
    let report = svc
        .analyze_code_impact("SharedContext", 3, 50)
        .expect("analyze_code_impact");
    let yaml = format_report(&report, OutputFormat::Yaml).expect("format yaml");

    assert!(
        yaml.contains("HolderService"),
        "Expected HolderService in impact report:\n{yaml}"
    );
    assert!(
        yaml.contains("ReaderHelper.ReadRoot"),
        "Expected ReaderHelper.ReadRoot in impact report:\n{yaml}"
    );
    assert!(
        yaml.contains("ReaderHelper.CountAll"),
        "Expected ReaderHelper.CountAll in impact report:\n{yaml}"
    );
    assert!(
        yaml.contains("USES_TYPE") || yaml.contains("OF_TYPE"),
        "Expected USES_TYPE/OF_TYPE in impact report:\n{yaml}"
    );
}

const PRICE_SERVICE: &str = r#"
namespace Shop;

public sealed class Order { }

public interface IRepo<TKey, TItem>
{
    Task SaveAsync(TItem item);
}

public sealed class PriceService
{
    public Task ResetAsync() => Task.CompletedTask;
    public Task RefreshAsync() => Task.CompletedTask;
}
"#;

const CALLS_BY_NAME: &str = "MATCH (a:Method)-[:CALLS]->(b:Method) RETURN a.name, b.name";

#[test]
fn razor_inject_directive_types_the_receiver_of_calls_in_code_block() {
    let ws = TempWorkspace::new("razor_inject");
    ws.write("Shop.csproj", r#"<Project Sdk="Microsoft.NET.Sdk.Web"></Project>"#);
    ws.write("PriceService.cs", PRICE_SERVICE);
    ws.write(
        "Prices.razor",
        r#"@page "/prices"
@inject PriceService Prices
@inject IRepo<int, Order> Orders

<button @onclick="ResetClicked">Reset</button>

@code {
    private async Task ResetClicked() { await Prices.ResetAsync(); }

    private async Task SaveClicked() { await Orders.SaveAsync(new Order()); }
}
"#,
    );
    // The explicit form always worked: both have to give the same edge.
    ws.write(
        "Explicit.razor",
        r#"@page "/explicit"

@code {
    [Inject] private PriceService Prices { get; set; } = default!;

    private async Task ExplicitClicked() { await Prices.ResetAsync(); }
}
"#,
    );

    let calls = query_pairs(&ws.scan(), CALLS_BY_NAME);

    for (caller, callee) in [
        ("ExplicitClicked", "ResetAsync"),
        ("ResetClicked", "ResetAsync"),
        ("SaveClicked", "SaveAsync"),
    ] {
        assert!(
            calls.contains(&(caller.to_string(), callee.to_string())),
            "missing {caller} -> {callee} in {calls:?}"
        );
    }
}

#[test]
fn csharp_var_bound_to_generic_service_resolution_types_the_receiver() {
    let ws = TempWorkspace::new("di_var");
    ws.write("Shop.csproj", r#"<Project Sdk="Microsoft.NET.Sdk.Worker"></Project>"#);
    ws.write("PriceService.cs", PRICE_SERVICE);
    ws.write(
        "Workers.cs",
        r#"
using Microsoft.Extensions.DependencyInjection;
namespace Shop;

public sealed class Workers(IServiceProvider sp)
{
    public async Task Required()
    {
        using var scope = sp.CreateScope();
        var prices = scope.ServiceProvider.GetRequiredService<PriceService>();
        await prices.ResetAsync();
    }

    public async Task Optional()
    {
        var prices = sp.GetService<PriceService>();
        if (prices != null) await prices.ResetAsync();
    }

    public async Task RequiredKeyed()
    {
        var prices = sp.GetRequiredKeyedService<PriceService>("eu");
        await prices.ResetAsync();
    }

    public async Task Keyed()
    {
        var prices = sp.GetKeyedService<PriceService>("eu");
        await prices!.ResetAsync();
    }

    public async Task NestedGeneric()
    {
        var orders = sp.GetRequiredService<IRepo<int, Order>>();
        await orders.SaveAsync(new Order());
    }
}
"#,
    );

    let calls = query_pairs(&ws.scan(), CALLS_BY_NAME);

    for (caller, callee) in [
        ("Required", "ResetAsync"),
        ("Optional", "ResetAsync"),
        ("RequiredKeyed", "ResetAsync"),
        ("Keyed", "ResetAsync"),
        ("NestedGeneric", "SaveAsync"),
    ] {
        assert!(
            calls.contains(&(caller.to_string(), callee.to_string())),
            "missing {caller} -> {callee} in {calls:?}"
        );
    }
    // Knowing the receiver must not link anything else of the same type.
    assert!(!calls.iter().any(|(_, callee)| callee == "RefreshAsync"), "{calls:?}");
}

#[test]
fn null_guard_keeps_the_receiver_type_of_calls_in_the_branch() {
    let ws = TempWorkspace::new("null_guard");
    ws.write("Shop.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#);
    ws.write(
        "Shop.cs",
        r#"
namespace Shop;

public sealed class PriceService { public void Reset() { } }

public sealed class Worker
{
    public void Guarded(PriceService prices) { if (prices is not null) prices.Reset(); }

    public void NotEqual(PriceService prices) { if (prices != null) prices.Reset(); }
}
"#,
    );

    let calls = query_pairs(&ws.scan(), "MATCH (a)-[:CALLS]->(b) RETURN a.name, b.name");

    for (caller, callee) in [("NotEqual", "Reset"), ("Guarded", "Reset")] {
        assert!(
            calls.contains(&(caller.to_string(), callee.to_string())),
            "missing {caller} -> {callee} in {calls:?}"
        );
    }
}
