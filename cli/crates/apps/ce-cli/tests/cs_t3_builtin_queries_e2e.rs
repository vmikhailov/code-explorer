//! Tier-3 Indexing-backed E2E companion tests for Built-In Queries & Repository Search/Outline,
//! ported from `CodeExplorer.Tests/BuiltInQueriesTests.cs` (9 indexing-backed E2E tests).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_analysis::AnalysisService;
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_server::handlers_extended::{check_structural_anomalies, get_file_outline};
use ce_server::workspace::WorkspacePaths;
use ce_storage::GraphStore;
use serde_json::Value;

static SEQ: AtomicU64 = AtomicU64::new(1);

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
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
    fn new_builtin(tag: &str) -> Self {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ce2_builtin_e2e_{tag}_{}_{}",
            std::process::id(),
            id
        ));
        std::fs::create_dir_all(root.join("ProjectA")).expect("create ProjectA");
        std::fs::create_dir_all(root.join("ProjectB")).expect("create ProjectB");

        std::fs::write(
            root.join("ProjectA/ProjectA.csproj"),
            r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#,
        )
        .expect("write ProjectA.csproj");

        let mut methods = String::new();
        for i in 1..=20 {
            methods.push_str(&format!("    public void Method{i}() {{ }}\n"));
        }
        let proj_a_code = format!(
            r#"namespace ProjectA;

public interface IOrderService
{{
    void ProcessOrder();
}}

public class OrderGodObject : IOrderService
{{
    public string DefaultRegion {{ get; set; }} = "eu-west-1";
    public void ProcessOrder() {{ }}
{methods}}}

public class DeadClass
{{
    public void UnusedMethod() {{ }}
}}
"#
        );
        std::fs::write(root.join("ProjectA/OrderGodObject.cs"), proj_a_code)
            .expect("write OrderGodObject.cs");

        std::fs::write(
            root.join("ProjectB/package.json"),
            r#"{"name":"ProjectB","dependencies":{"@nestjs/common":"^10.0.0"}}"#,
        )
        .expect("write package.json");
        std::fs::write(
            root.join("ProjectB/OrdersController.ts"),
            r#"import { Controller, Post, Get } from '@nestjs/common';

@Controller('orders')
export class OrdersController {
    @Post('charge')
    async chargeOrder() {}

    @Get('status')
    async getOrderStatus() {}
}
"#,
        )
        .expect("write OrdersController.ts");

        let db = root.join(".ce").join("graph.db");
        std::fs::create_dir_all(db.parent().unwrap()).expect("create .ce dir");
        let env = &*ENV;
        let mut opts = IndexOptions::new(&root, &db);
        opts.clear = true;
        IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .expect("scan builtin workspace");

        Self { root, db }
    }

    fn store(&self) -> GraphStore {
        GraphStore::open_read_only(&self.db).expect("open graph.db")
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn e2e_get_project_entry_points_returns_rows() {
    let ws = TempWorkspace::new_builtin("entry_points");
    let store = ws.store();
    let res = store
        .execute_cypher(
            r#"MATCH (ep)-[:DECLARED_IN]->(p:Project)
WHERE (ep:Endpoint OR ep:EntryPoint) AND p.name = 'ProjectB'
OPTIONAL MATCH (ep)-[:TRIGGERS|IMPLEMENTED_BY]->(fn:Function)
RETURN coalesce(fn.name, ep.name) AS entryPoint"#,
            &BTreeMap::new(),
        )
        .expect("query entry points");
    let names: Vec<&str> = res
        .rows
        .iter()
        .filter_map(|r| r.first().and_then(Value::as_str))
        .collect();
    assert!(!names.is_empty(), "expected entry points for ProjectB");
    assert!(
        names
            .iter()
            .any(|n| *n == "chargeOrder" || *n == "getOrderStatus"),
        "names={names:?}"
    );
}

#[test]
fn e2e_find_refactor_god_objects_returns_rows() {
    let ws = TempWorkspace::new_builtin("god_objects");
    let store = ws.store();
    let res = store
        .execute_cypher(
            r#"MATCH (p:Project)<-[:BELONGS_TO]-(ps:ProjectSyntax)-[:CONTAINS]->(c:Type)
WHERE p.name = 'ProjectA'
  AND coalesce(c.type_kind, c.kind, 'class') = 'class'
MATCH (c)-[:HAS_METHOD|HAS_MEMBER]->(member)
WITH c, count(member) AS memberCount WHERE memberCount > 15
RETURN c.name AS name, memberCount
ORDER BY memberCount DESC"#,
            &BTreeMap::new(),
        )
        .expect("query god objects");
    assert!(!res.rows.is_empty(), "expected OrderGodObject");
    assert_eq!(res.rows[0][0].as_str(), Some("OrderGodObject"));
}

#[test]
fn e2e_find_refactor_dead_code_returns_rows() {
    let ws = TempWorkspace::new_builtin("dead_code");
    let store = ws.store();
    let call_res = check_structural_anomalies(&store, "dead_code", Some("ProjectA"), 50);
    assert!(!call_res.is_error);
    let ce_server::ContentBlock::Text { text } = &call_res.content[0];
    assert!(
        text.contains("UnusedMethod") || text.contains("DeadClass"),
        "dead_code output:\n{text}"
    );
}

#[test]
fn e2e_get_file_outline_returns_rows() {
    let ws = TempWorkspace::new_builtin("file_outline");
    let store = ws.store();
    let paths = WorkspacePaths {
        root: ws.root.clone(),
        db_path: ws.db.clone(),
    };
    let out = get_file_outline(&store, &paths, "ProjectB/OrdersController.ts");
    assert!(!out.is_error);
    let ce_server::ContentBlock::Text { text } = &out.content[0];
    assert!(text.contains("OrdersController"), "{text}");
}

#[test]
fn e2e_find_symbol_queries_return_matches() {
    let ws = TempWorkspace::new_builtin("find_sym");
    let store = ws.store();
    let svc = AnalysisService::new(&store);

    let cls = svc
        .find_symbol_with_mode("OrdersController", Some("Class"), None, None, 20)
        .expect("find Class");
    assert!(!cls.matches.is_empty(), "expected OrdersController class");

    let iface = svc
        .find_symbol_with_mode("IOrderService", Some("Interface"), None, None, 20)
        .expect("find Interface");
    assert!(!iface.matches.is_empty(), "expected IOrderService interface");

    let func = svc
        .find_symbol_with_mode("chargeOrder", Some("Function"), None, None, 20)
        .expect("find Function");
    assert!(!func.matches.is_empty(), "expected chargeOrder function");
}

#[test]
fn e2e_get_architecture_map_returns_projects() {
    let ws = TempWorkspace::new_builtin("arch_map");
    let store = ws.store();
    let svc = AnalysisService::new(&store);
    let map = svc.architecture_map(None).expect("architecture_map");
    let names: Vec<&str> = map.projects.iter().map(|p| p.name.as_str()).collect();
    assert!(
        names.iter().any(|n| n.eq_ignore_ascii_case("ProjectA")),
        "names={names:?}"
    );
    assert!(
        names.iter().any(|n| n.eq_ignore_ascii_case("ProjectB")),
        "names={names:?}"
    );
    assert!(map.stats.total_projects >= 2);
}

#[test]
fn e2e_inspect_data_lineage_empty_table_returns_without_error() {
    let ws = TempWorkspace::new_builtin("empty_lineage");
    let store = ws.store();
    let svc = AnalysisService::new(&store);
    let rep = svc.inspect_data_lineage("").expect("empty lineage");
    assert!(rep.tables.is_empty());
    assert_eq!(rep.tables_matched, 0);
}

#[test]
fn e2e_repository_symbol_search_and_directory_outline() {
    let ws = TempWorkspace::new_builtin("repo_search_outline");
    let store = ws.store();
    let svc = AnalysisService::new(&store);

    let cls_rep = svc
        .find_symbol_with_mode("OrdersController", None, None, None, 20)
        .expect("find OrdersController");
    let cls_yaml = serde_yaml::to_string(&cls_rep).unwrap();
    assert!(cls_yaml.contains("ProjectB/OrdersController.ts"), "{cls_yaml}");
    assert!(
        !cls_yaml.contains(&ws.root.to_string_lossy().to_string()),
        "{cls_yaml}"
    );

    let mem_rep = svc
        .find_symbol_with_mode("DefaultRegion", Some("Variable"), None, None, 20)
        .expect("find DefaultRegion");
    let mem_yaml = serde_yaml::to_string(&mem_rep).unwrap();
    assert!(mem_yaml.contains("DefaultRegion"), "{mem_yaml}");
    assert!(mem_yaml.contains("ProjectA/OrderGodObject.cs"), "{mem_yaml}");
    assert!(!mem_yaml.contains(":sym:"), "{mem_yaml}");

    let missing_rep = svc
        .find_symbol_with_mode("TerraformNonExistentProvisioner", None, None, None, 20)
        .expect("find missing");
    assert!(missing_rep.matches.is_empty());

    let paths = WorkspacePaths {
        root: ws.root.clone(),
        db_path: ws.db.clone(),
    };
    let abs_file = ws.root.join("ProjectA/OrderGodObject.cs");
    let abs_out = get_file_outline(&store, &paths, &abs_file.to_string_lossy());
    let ce_server::ContentBlock::Text { text: abs_text } = &abs_out.content[0];
    assert!(abs_text.contains("OrderGodObject"), "{abs_text}");
    assert!(abs_text.contains("IOrderService"), "{abs_text}");

    let dir_out = get_file_outline(&store, &paths, "ProjectA");
    let ce_server::ContentBlock::Text { text: dir_text } = &dir_out.content[0];
    assert!(dir_text.contains("OrderGodObject"), "{dir_text}");

    let root_out = get_file_outline(&store, &paths, ".");
    let ce_server::ContentBlock::Text { text: root_text } = &root_out.content[0];
    assert!(root_text.contains("OrderGodObject"), "{root_text}");
    assert!(root_text.contains("OrdersController"), "{root_text}");
}
