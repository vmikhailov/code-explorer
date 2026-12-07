use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::ids;
use ce_parsers_shared::{
    extract_file_node, ExtractedEdge, ExtractedNode, LanguageParser, ParseContext, ParseResult,
    ParsedFile, ParserRegistry, UnresolvedRef,
};
use ce_storage::GraphStore;

use super::*;

struct MiniLangParser;

impl LanguageParser for MiniLangParser {
    fn name(&self) -> &'static str {
        "mini"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["mini"]
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        let fid = ctx.file_id();
        pf.add_node(extract_file_node(ctx, self.name()));

        let mut current_fn: Option<String> = None;
        for (idx, raw_line) in ctx.source.lines().enumerate() {
            let line = raw_line.trim();
            let line_no = (idx + 1) as u32;
            if let Some(rest) = line.strip_prefix("fn ") {
                let name = rest.trim_end_matches("()").trim();
                let fn_id = ids::function_id(ctx.file_path, name);
                pf.add_node(
                    ExtractedNode::new(&fn_id, NodeKind::Function, name)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_line_range(line_no, line_no)
                        .with_language("mini"),
                );
                pf.add_edge(ExtractedEdge::new(&fid, &fn_id, RelationshipKind::Contains));
                current_fn = Some(fn_id);
            } else if let Some(rest) = line.strip_prefix("call ")
                && let Some(ref from_id) = current_fn {
                    pf.add_unresolved(
                        UnresolvedRef::new(from_id, rest.trim(), RelationshipKind::Calls)
                            .with_line(line_no),
                    );
                }
        }
        Ok(pf)
    }
}

fn make_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ce_indexing_{label}_{nanos}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn full_scan_writes_v7_db_queryable_by_ce_storage() {
    let root = make_temp_dir("full_scan");
    let app_dir = root.join("crates").join("app");
    let core_dir = root.join("crates").join("core");
    fs::create_dir_all(app_dir.join("src")).unwrap();
    fs::create_dir_all(core_dir.join("src")).unwrap();

    fs::write(
        core_dir.join("Cargo.toml"),
        "[package]\nname = \"demo-core\"\nversion = \"0.1.0\"\n\n[dependencies]\nserde = \"1.0\"\n",
    )
    .unwrap();
    fs::write(
        app_dir.join("Cargo.toml"),
        "[package]\nname = \"demo-app\"\nversion = \"0.1.0\"\n\n[dependencies]\ndemo-core = { path = \"../core\" }\n",
    )
    .unwrap();

    fs::write(
        core_dir.join("src").join("lib.mini"),
        "fn compute()\n",
    )
    .unwrap();
    fs::write(
        app_dir.join("src").join("main.mini"),
        "fn main()\n  call compute\n",
    )
    .unwrap();

    let db_path = root.join(".codeexplorer").join("graph.db");
    let mut reg = ParserRegistry::new();
    reg.register(MiniLangParser);

    let scanner = WorkspaceScanner::new(&reg);
    let opts = ScanOptions::new(&root)
        .with_output_db(&db_path)
        .with_respect_gitignore(false);
    let stats = scanner.scan(&opts).expect("scan succeeds");

    assert_eq!(stats.projects_discovered, 2);
    assert_eq!(stats.files_parsed, 2);
    assert_eq!(stats.unresolved_refs_total, 1);
    assert_eq!(stats.unresolved_refs_resolved, 1);
    assert!(stats.nodes_written >= 6);
    assert!(stats.edges_written >= 5);

    // Open written DB with ce-storage::GraphStore (read-only) and run real Cypher queries!
    let store = GraphStore::open_read_only(&db_path).expect("open written v7 db");
    assert_eq!(store.schema_version(), 7);

    let empty = std::collections::BTreeMap::new();
    let calls = store
        .execute_cypher(
            "MATCH (a:Function)-[:CALLS]->(b:Function) RETURN a.name, b.name",
            &empty,
        )
        .expect("cypher CALLS query");
    assert_eq!(calls.rows.len(), 1);
    assert_eq!(calls.rows[0][0], serde_json::json!("main"));
    assert_eq!(calls.rows[0][1], serde_json::json!("compute"));

    let proj_deps = store
        .execute_cypher(
            "MATCH (p1:Project)-[:DEPENDS_ON]->(p2:Project) RETURN p1.name, p2.name",
            &empty,
        )
        .expect("cypher project DEPENDS_ON query");
    assert_eq!(proj_deps.rows.len(), 1);
    assert_eq!(proj_deps.rows[0][0], serde_json::json!("demo-app"));
    assert_eq!(proj_deps.rows[0][1], serde_json::json!("demo-core"));

    let pkg_deps = store
        .execute_cypher(
            "MATCH (p:Project)-[:DEPENDS_ON]->(pkg:Package) RETURN p.name, pkg.name",
            &empty,
        )
        .expect("cypher package DEPENDS_ON query");
    assert_eq!(pkg_deps.rows.len(), 1);
    assert_eq!(pkg_deps.rows[0][0], serde_json::json!("demo-core"));
    assert_eq!(pkg_deps.rows[0][1], serde_json::json!("serde"));

    // Verify materialized workload nodes, Folder hierarchy, DECLARED_IN, and SHA-256 content_hash.
    let workloads = store
        .execute_cypher(
            "MATCH (l1:Library)-[:DEPENDS_ON]->(l2:Library) RETURN l1.name, l2.name",
            &empty,
        )
        .expect("cypher workload DEPENDS_ON query");
    assert_eq!(workloads.rows.len(), 1);
    assert_eq!(workloads.rows[0][0], serde_json::json!("demo-app"));
    assert_eq!(workloads.rows[0][1], serde_json::json!("demo-core"));

    let folders = store
        .execute_cypher(
            "MATCH (d:Folder)-[:CONTAINS]->(f:File) RETURN d.name, f.name",
            &empty,
        )
        .expect("cypher Folder CONTAINS File query");
    assert_eq!(folders.rows.len(), 2);

    let declared_in = store
        .execute_cypher(
            "MATCH (fn:Function)-[:DECLARED_IN]->(f:File) RETURN fn.name, f.name",
            &empty,
        )
        .expect("cypher DECLARED_IN query");
    assert_eq!(declared_in.rows.len(), 2);

    let reg = store
        .execute_sql(
            "SELECT content_hash FROM file_registry",
            &std::collections::BTreeMap::new(),
        )
        .expect("file_registry query");
    assert_eq!(reg.rows.len(), 2);
    for row in &reg.rows {
        let hash = row[0].as_str().expect("hash str");
        assert_eq!(hash.len(), 64, "expected 64-char SHA-256 hex digest, got {hash}");
    }

    drop(store);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn discovers_csproj_and_package_json_manifests() {
    let root = make_temp_dir("polyglot_manifests");
    let api_dir = root.join("Api");
    let core_dir = root.join("Core");
    let web_dir = root.join("web");
    fs::create_dir_all(&api_dir).unwrap();
    fs::create_dir_all(&core_dir).unwrap();
    fs::create_dir_all(&web_dir).unwrap();

    fs::write(
        core_dir.join("Core.csproj"),
        "<Project Sdk=\"Microsoft.NET.Sdk\">\n  <ItemGroup>\n    <PackageReference Include=\"Newtonsoft.Json\" Version=\"13.0.3\" />\n  </ItemGroup>\n</Project>\n",
    )
    .unwrap();
    fs::write(
        api_dir.join("Api.csproj"),
        "<Project Sdk=\"Microsoft.NET.Sdk.Web\">\n  <ItemGroup>\n    <ProjectReference Include=\"..\\Core\\Core.csproj\" />\n  </ItemGroup>\n</Project>\n",
    )
    .unwrap();
    fs::write(
        web_dir.join("package.json"),
        "{\"name\": \"web-app\", \"dependencies\": {\"react\": \"^19.0.0\"}, \"devDependencies\": {\"typescript\": \"^5.8.0\"}}",
    )
    .unwrap();

    let files = vec![
        "Api/Api.csproj".to_owned(),
        "Core/Core.csproj".to_owned(),
        "web/package.json".to_owned(),
    ];
    let res = discover_projects(&root, &files);
    assert_eq!(res.projects.len(), 3);
    assert!(res
        .edges
        .iter()
        .any(|e| e.from_id == "ws:p:Api:" && e.to_id == "ws:p:Core:" && e.kind == RelationshipKind::DependsOn));
    assert!(res
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Package && n.id == "ws:pkg:nuget:newtonsoft.json"));
    assert!(res
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Package && n.id == "ws:pkg:npm:react"));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn excludes_non_project_dirs_and_respects_slnx_and_emits_workloads() {
    let root = make_temp_dir("slnx_and_excludes");
    let core_dir = root.join("cli/src/Core");
    let app_dir = root.join("cli/src/App");
    let tests_dir = root.join("cli/tests/Core.Tests");
    let sample_dir = root.join("cli/tests/SampleProjects/demo");
    let bench_dir = root.join("benchmarks/case1");
    let site_dir = root.join("site");
    let unlisted_dir = root.join("cli/src/Unlisted");
    for d in [
        &core_dir,
        &app_dir,
        &tests_dir,
        &sample_dir,
        &bench_dir,
        &site_dir,
        &unlisted_dir,
    ] {
        fs::create_dir_all(d).unwrap();
    }

    fs::write(
        root.join("cli/Demo.slnx"),
        "<Solution>\n  <Project Path=\"src/Core/Core.csproj\" />\n  <Project Path=\"src/App/App.csproj\" />\n  <Project Path=\"tests/Core.Tests/Core.Tests.csproj\" />\n</Solution>\n",
    )
    .unwrap();
    fs::write(core_dir.join("Core.csproj"), "<Project Sdk=\"Microsoft.NET.Sdk\" />").unwrap();
    fs::write(
        app_dir.join("App.csproj"),
        "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><OutputType>Exe</OutputType></PropertyGroup><ItemGroup><ProjectReference Include=\"..\\Core\\Core.csproj\" /></ItemGroup></Project>",
    )
    .unwrap();
    fs::write(
        tests_dir.join("Core.Tests.csproj"),
        "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><IsTestProject>true</IsTestProject></PropertyGroup><ItemGroup><ProjectReference Include=\"..\\..\\src\\Core\\Core.csproj\" /></ItemGroup></Project>",
    )
    .unwrap();
    fs::write(sample_dir.join("Demo.csproj"), "<Project Sdk=\"Microsoft.NET.Sdk\" />").unwrap();
    fs::write(unlisted_dir.join("Unlisted.csproj"), "<Project Sdk=\"Microsoft.NET.Sdk\" />").unwrap();
    fs::write(bench_dir.join("package.json"), "{\"name\":\"bench\"}").unwrap();
    fs::write(site_dir.join("package.json"), "{\"name\":\"site\"}").unwrap();

    let files = vec![
        "cli/Demo.slnx".to_owned(),
        "cli/src/Core/Core.csproj".to_owned(),
        "cli/src/App/App.csproj".to_owned(),
        "cli/tests/Core.Tests/Core.Tests.csproj".to_owned(),
        "cli/tests/SampleProjects/demo/Demo.csproj".to_owned(),
        "cli/src/Unlisted/Unlisted.csproj".to_owned(),
        "benchmarks/case1/package.json".to_owned(),
        "site/package.json".to_owned(),
    ];

    let res = discover_projects(&root, &files);
    assert_eq!(res.projects.len(), 3, "only the 3 .slnx projects should be discovered");

    // Concrete workload nodes materialized alongside Project nodes (lowercase canonical names matching C#).
    assert!(res.nodes.iter().any(|n| n.kind == NodeKind::Library && n.name == "core"));
    assert!(res.nodes.iter().any(|n| n.kind == NodeKind::CliTool && n.name == "app"));
    assert!(res.nodes.iter().any(|n| n.kind == NodeKind::TestSuite && n.name == "core.tests"));

    // Workload -> Workload DEPENDS_ON and TestSuite -> Library TESTS edges.
    let core_wl = res.projects.iter().find(|p| p.name == "Core").unwrap().workload_id.as_str();
    let app_wl = res.projects.iter().find(|p| p.name == "App").unwrap().workload_id.as_str();
    let tests_wl = res.projects.iter().find(|p| p.name == "Core.Tests").unwrap().workload_id.as_str();
    assert!(res.edges.iter().any(|e| {
        e.from_id == app_wl
            && e.to_id == core_wl
            && e.kind == RelationshipKind::DependsOn
    }));
    assert!(res.edges.iter().any(|e| {
        e.from_id == tests_wl
            && e.to_id == core_wl
            && e.kind == RelationshipKind::Tests
    }));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn materializes_derived_edges_folders_and_sha256_hash() {
    // 1. Verify SHA-256 content hash matches standard digest for "hello"
    assert_eq!(
        sha256_hex(b"hello"),
        "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
    );

    // 2. Verify derived edges post-pass: HAS_METHOD, HAS_MEMBER, DECLARED_IN, DECLARES,
    // USES_TYPE, ACCESSED_BY, IMPLEMENTED_BY, TRANSITIVELY_CALLS.
    let file_id = ids::file_id("src/order.cs");
    let proj_id = ids::project_id("src");
    let iface_id = ids::type_id("src/order.cs", "IOrderRepo");
    let type_id = ids::type_id("src/order.cs", "OrderService");
    let fn_a = ids::function_id("src/order.cs", "PlaceOrder");
    let fn_b = ids::function_id("src/order.cs", "Validate");
    let fn_c = ids::function_id("src/order.cs", "Save");
    let member_id = ids::member_id("src/order.cs", "_repo");
    let table_id = ids::table_id("orders");

    let nodes = vec![
        ExtractedNode::new(&proj_id, NodeKind::Project, "Src").with_path("src"),
        ExtractedNode::new(&file_id, NodeKind::File, "order.cs").with_path("src/order.cs"),
        ExtractedNode::new(&iface_id, NodeKind::Type, "IOrderRepo").with_file_path("src/order.cs"),
        ExtractedNode::new(&type_id, NodeKind::Type, "OrderService").with_file_path("src/order.cs"),
        ExtractedNode::new(&fn_a, NodeKind::Function, "PlaceOrder").with_file_path("src/order.cs"),
        ExtractedNode::new(&fn_b, NodeKind::Function, "Validate").with_file_path("src/order.cs"),
        ExtractedNode::new(&fn_c, NodeKind::Function, "Save").with_file_path("src/order.cs"),
        ExtractedNode::new(&member_id, NodeKind::Member, "_repo").with_file_path("src/order.cs"),
        ExtractedNode::new(&table_id, NodeKind::Table, "orders"),
        ExtractedNode::new("ws:sym:src/order.cs:Query:q1", NodeKind::Query, "INSERT Query: orders")
            .with_file_path("src/order.cs"),
    ];

    let edges = vec![
        ExtractedEdge::new(&proj_id, &file_id, RelationshipKind::Contains),
        ExtractedEdge::new(&file_id, &type_id, RelationshipKind::Contains),
        ExtractedEdge::new(&type_id, &fn_a, RelationshipKind::Contains),
        ExtractedEdge::new(&type_id, &member_id, RelationshipKind::Contains),
        ExtractedEdge::new(&member_id, &iface_id, RelationshipKind::OfType),
        ExtractedEdge::new(&type_id, &iface_id, RelationshipKind::Implements),
        ExtractedEdge::new(&fn_a, &fn_b, RelationshipKind::Calls),
        ExtractedEdge::new(&fn_b, &fn_c, RelationshipKind::Calls),
        ExtractedEdge::new(&fn_c, &table_id, RelationshipKind::WritesTo),
        ExtractedEdge::new(&fn_c, "ws:sym:src/order.cs:Query:q1", RelationshipKind::QueriesDb),
    ];

    let derived = materialize_derived_edges(&nodes, &edges);
    let has = |from: &str, to: &str, kind: RelationshipKind| {
        derived
            .iter()
            .any(|e| e.from_id == from && e.to_id == to && e.kind == kind)
    };

    assert!(has(&type_id, &fn_a, RelationshipKind::HasMethod));
    assert!(has(&type_id, &member_id, RelationshipKind::HasMember));
    assert!(has(&fn_a, &type_id, RelationshipKind::DeclaredIn));
    assert!(has(&fn_a, &file_id, RelationshipKind::DeclaredIn));
    assert!(has(&type_id, &file_id, RelationshipKind::DeclaredIn));
    // C# emits `UsesType` strictly from function parameter/return annotations and `ImplementedBy`
    // strictly for `Workload -> Project` (never reverse `Type -> Type`).
    assert!(!has(&member_id, &iface_id, RelationshipKind::UsesType));
    assert!(!has(&type_id, &iface_id, RelationshipKind::UsesType));
    assert!(!has(&iface_id, &type_id, RelationshipKind::ImplementedBy));
    assert!(has(&table_id, &fn_c, RelationshipKind::AccessedBy));
    // C# `TransitivelyCalls` links downstream sinks (`Query`, `Database`, `ExternalService`)
    // back to upstream `Function` callers across the call graph.
    assert!(has(
        "ws:sym:src/order.cs:Query:q1",
        &fn_a,
        RelationshipKind::TransitivelyCalls
    ));
    assert!(has(
        "ws:sym:src/order.cs:Query:q1",
        &fn_b,
        RelationshipKind::TransitivelyCalls
    ));
    assert!(!has(&fn_a, &fn_b, RelationshipKind::TransitivelyCalls));
}
