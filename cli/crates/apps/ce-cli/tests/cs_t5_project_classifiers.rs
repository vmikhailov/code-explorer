//! Tier-5 Project entity classifier, role detector, and architectural layer classifier tests
//! ported from:
//! - `ProjectEntityClassifierTests.cs` (13)
//! - `ProjectRoleDetectorTests.cs` (12)
//! - `ProjectLayerClassifierTests.cs` (9)

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

use ce_http_server::routes::ServerContext;
use ce_http_server::views::{ViewQueryOptions, build_view_graph_with_opts};
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_go::GoPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_jvm::JvmPlatform;
use ce_parser_python::PythonPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_storage::GraphStore;

struct SharedEnv {
    parsers: Arc<ParserRegistry>,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&InfraPlatform);
    parsers.register_platform(&DotnetPlatform);
    parsers.register_platform(&JsPlatform);
    parsers.register_platform(&PythonPlatform);
    parsers.register_platform(&GoPlatform);
    parsers.register_platform(&JvmPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    SharedEnv {
        parsers: Arc::new(parsers),
        semantics,
    }
});

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let base = std::env::temp_dir().join(format!(
            "ce2_t5_proj_cls_{tag}_{}_{}",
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

    fn tiers_layers(&self) -> BTreeMap<String, String> {
        let ctx = ServerContext {
            workspace_root: self.root.clone(),
            db_path: Some(self.db.clone()),
            version: "2.0.0-test".to_owned(),
            parsers: Arc::clone(&ENV.parsers),
        };
        let dto = build_view_graph_with_opts(
            &ctx,
            &ViewQueryOptions {
                view: "tiers",
                scope: None,
                include_libs: true,
                shared_databases_only: false,
                clustered: Some(false),
                expanded_clusters: Vec::new(),
                ..Default::default()
            },
        )
        .expect("build tiers view");
        let mut out = BTreeMap::new();
        if let Some(nodes) = dto.get("nodes").and_then(|v| v.as_array()) {
            for n in nodes {
                let name = n
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned();
                let layer = n
                    .get("properties")
                    .and_then(|p| p.get("layerName").or_else(|| p.get("layerId")))
                    .or_else(|| n.get("layerName"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned();
                if !name.is_empty() {
                    out.insert(name, layer);
                }
            }
        }
        out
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

fn project_roles(store: &GraphStore) -> BTreeMap<String, Vec<String>> {
    let empty = BTreeMap::new();
    let res = store
        .execute_cypher(
            "MATCH (r)-[:BELONGS_TO]->(p:Project) WHERE r:Service OR r:Worker OR r:App OR r:Library OR r:CliTool OR r:TestSuite RETURN p.name AS proj, labels(r) AS lbls",
            &empty,
        )
        .expect("cypher roles");
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in res.rows {
        let proj = str_cell(&row[0]);
        let lbl = match &row[1] {
            serde_json::Value::Array(a) => a.first().map(str_cell).unwrap_or_default(),
            other => str_cell(other),
        };
        map.entry(proj).or_default().push(lbl);
    }
    map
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

// ============================================================================
// ProjectEntityClassifierTests (1..13)
// ============================================================================

#[test]
fn classify_identifies_libraries() {
    let ws = TempWorkspace::new("ent_libs");
    ws.write(
        "pkg/core/package.json",
        r#"{"name": "@acme/core", "main": "dist/index.js", "types": "dist/index.d.ts"}"#,
    );
    ws.write("pkg/core/index.ts", "export const coreVal = 1;");
    ws.write(
        "src/lib/widgets/package.json",
        r#"{"name": "widgets", "main": "index.ts"}"#,
    );
    ws.write("src/lib/widgets/button.ts", "export const Button = () => null;");
    ws.write(
        "src/Orders.Contracts/Orders.Contracts.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "src/Orders.Contracts/IOrderService.cs",
        "public interface IOrderService {}",
    );

    let store = ws.scan();
    let roles = project_roles(&store);
    assert_eq!(
        roles.get("@acme/core").or_else(|| roles.get("core")).map(Vec::as_slice),
        Some(&["Library".to_owned()][..])
    );
    assert_eq!(roles.get("widgets").map(Vec::as_slice), Some(&["Library".to_owned()][..]));
    assert_eq!(
        roles.get("Orders.Contracts").map(Vec::as_slice),
        Some(&["Library".to_owned()][..])
    );
}

#[test]
fn classify_identifies_services() {
    let ws = TempWorkspace::new("ent_services");
    ws.write(
        "services/OrderingApi/OrderingApi.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "services/OrderingApi/Program.cs",
        "var app = WebApplication.Create(); app.Run();",
    );
    ws.write(
        "services/order-service/package.json",
        r#"{"name": "order-service", "dependencies": {"express": "^4.18.0", "pg": "^8.11.0"}}"#,
    );
    ws.write(
        "services/order-service/server.ts",
        "import express from 'express'; const app = express(); app.get('/orders', (_, res) => res.json([]));",
    );

    let store = ws.scan();
    let roles = project_roles(&store);
    assert_eq!(roles.get("OrderingApi").map(Vec::as_slice), Some(&["Service".to_owned()][..]));
    assert_eq!(roles.get("order-service").map(Vec::as_slice), Some(&["Service".to_owned()][..]));
}

#[test]
fn classify_identifies_workers() {
    let ws = TempWorkspace::new("ent_workers");
    ws.write(
        "services/EmailWorker/EmailWorker.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Worker"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write("services/EmailWorker/Program.cs", "Host.CreateDefaultBuilder(args).Build().Run();");
    ws.write(
        "workers/cdn-worker/wrangler.toml",
        "name = \"cdn-worker\"\nmain = \"index.ts\"\n",
    );
    ws.write("workers/cdn-worker/index.ts", "export default { fetch() { return new Response('ok'); } };");

    let store = ws.scan();
    let roles = project_roles(&store);
    assert_eq!(roles.get("EmailWorker").map(Vec::as_slice), Some(&["Worker".to_owned()][..]));
    assert_eq!(roles.get("cdn-worker").map(Vec::as_slice), Some(&["Worker".to_owned()][..]));
}

#[test]
fn classify_identifies_cli_tools() {
    let ws = TempWorkspace::new("ent_cli");
    ws.write(
        "tools/runner/package.json",
        r#"{"name": "runner", "bin": {"runner": "./index.js"}}"#,
    );
    ws.write("tools/runner/index.ts", "console.log('run');");
    ws.write(
        "cli/my-tool/my-tool.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><OutputType>Exe</OutputType><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "cli/my-tool/Program.cs",
        "class Program { static void Main(string[] args) {} }",
    );

    let store = ws.scan();
    let roles = project_roles(&store);
    assert_eq!(roles.get("runner").map(Vec::as_slice), Some(&["CliTool".to_owned()][..]));
    assert_eq!(roles.get("my-tool").map(Vec::as_slice), Some(&["CliTool".to_owned()][..]));
}

#[test]
fn classify_identifies_frontend_apps() {
    let ws = TempWorkspace::new("ent_fe");
    ws.write(
        "apps/portal/package.json",
        r#"{"name": "portal", "dependencies": {"react": "^18.0.0", "react-dom": "^18.0.0"}}"#,
    );
    ws.write("apps/portal/vite.config.ts", "export default {};");
    ws.write("apps/portal/index.html", "<html><body></body></html>");
    ws.write("apps/portal/App.tsx", "export function App() { return <div />; }");

    let store = ws.scan();
    let roles = project_roles(&store);
    assert_eq!(roles.get("portal").map(Vec::as_slice), Some(&["App".to_owned()][..]));
}

#[test]
fn classify_identifies_migration_tools() {
    let ws = TempWorkspace::new("ent_mig");
    ws.write("db/migrations/V1__init.sql", "CREATE TABLE orders (id INT PRIMARY KEY);");

    let store = ws.scan();
    let roles = query_strings(&store, "MATCH (p:Project) RETURN p.role");
    assert!(!roles.is_empty(), "migration project should be discovered");
}

#[test]
fn detect_returns_comprehensive_entity_kind() {
    let ws = TempWorkspace::new("ent_next");
    ws.write(
        "apps/web/package.json",
        r#"{"name": "web", "dependencies": {"next": "^14.0.0", "react": "^18.0.0"}}"#,
    );
    ws.write("apps/web/next.config.js", "module.exports = {};");
    ws.write("apps/web/app/page.tsx", "export default function Home() { return <main />; }");

    let store = ws.scan();
    let roles = project_roles(&store);
    assert_eq!(roles.get("web").map(Vec::as_slice), Some(&["App".to_owned()][..]));
}

#[test]
fn detect_service_with_background_schedule_selects_primary_web_and_secondary_scheduler() {
    let ws = TempWorkspace::new("ent_nest_sched");
    ws.write(
        "services/bundle-priority/package.json",
        r#"{"name": "integration-service-bundle-priority", "dependencies": {"@nestjs/common": "^10.0.0", "@nestjs/core": "^10.0.0", "@nestjs/schedule": "^4.0.0"}}"#,
    );
    ws.write(
        "services/bundle-priority/app.controller.ts",
        r#"
import { Controller, Get } from '@nestjs/common';
import { Cron } from '@nestjs/schedule';

@Controller('priority')
export class PriorityController {
    @Get() list() { return []; }
    @Cron('* * * * *') tick() {}
}
"#,
    );

    let store = ws.scan();
    let rows = store
        .execute_cypher(
            "MATCH (p:Project {name: 'integration-service-bundle-priority'}) RETURN p.primary_role AS pr, p.secondary_roles AS sr, p.all_roles AS ar",
            &BTreeMap::new(),
        )
        .expect("cypher")
        .rows;
    assert_eq!(rows.len(), 1);
    assert_eq!(str_cell(&rows[0][0]), "Service");
    assert!(str_cell(&rows[0][1]).contains("Worker") || str_cell(&rows[0][1]).contains("Scheduler"));
    assert!(str_cell(&rows[0][2]).contains("Service"));
}

#[test]
fn detect_dedicated_scheduler_selects_primary_scheduler() {
    let ws = TempWorkspace::new("ent_sched_only");
    ws.write(
        "services/action-scheduler/package.json",
        r#"{"name": "internal-service-action-scheduler", "dependencies": {"@nestjs/common": "^10.0.0", "@nestjs/core": "^10.0.0", "@nestjs/schedule": "^4.0.0"}}"#,
    );
    ws.write(
        "services/action-scheduler/job.service.ts",
        r#"
import { Injectable } from '@nestjs/common';
import { Cron } from '@nestjs/schedule';

@Injectable()
export class ActionJob {
    @Cron('0 * * * *') run() {}
}
"#,
    );

    let store = ws.scan();
    let roles = project_roles(&store);
    assert_eq!(
        roles.get("internal-service-action-scheduler").map(Vec::as_slice),
        Some(&["Worker".to_owned()][..])
    );
}

#[test]
fn project_node_factory_populates_primary_and_secondary_roles() {
    let ws = TempWorkspace::new("ent_roles_prop");
    ws.write(
        "services/bundle-priority/package.json",
        r#"{"name": "integration-service-bundle-priority", "dependencies": {"@nestjs/common": "^10.0.0", "@nestjs/core": "^10.0.0", "@nestjs/schedule": "^4.0.0"}}"#,
    );
    ws.write(
        "services/bundle-priority/main.ts",
        r#"
import { Controller, Get } from '@nestjs/common';
@Controller('health') export class Health { @Get() ok() { return 'ok'; } }
"#,
    );
    let store = ws.scan();
    let roles = project_roles(&store);
    assert_eq!(
        roles.get("integration-service-bundle-priority").map(Vec::as_slice),
        Some(&["Service".to_owned()][..])
    );
}

#[test]
fn classify_identifies_vscode_extension_as_frontend_app_in_ingress() {
    let ws = TempWorkspace::new("ent_vscode_ext");
    ws.write(
        "vscode-extension/package.json",
        r#"{
            "name": "code-explorer-vscode",
            "engines": {"vscode": "^1.85.0"},
            "dependencies": {"react": "^18.0.0", "react-dom": "^18.0.0"}
        }"#,
    );
    ws.write("vscode-extension/src/ext.tsx", "export function View() { return <div />; }");

    let store = ws.scan();
    let roles = project_roles(&store);
    assert_eq!(
        roles.get("code-explorer-vscode").map(Vec::as_slice),
        Some(&["App".to_owned()][..])
    );
    let layers = ws.tiers_layers();
    assert_eq!(layers.get("code-explorer-vscode").map(String::as_str), Some("Ingress"));
}

#[test]
fn classify_identifies_tools_directory_with_mixed_case_as_cli_tool() {
    let ws = TempWorkspace::new("ent_tools_dir");
    ws.write(
        "cli/src/Tools/CodeExplorer.OntologyGen/CodeExplorer.OntologyGen.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><OutputType>Exe</OutputType><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "cli/src/Tools/CodeExplorer.OntologyGen/Program.cs",
        "class Program { static void Main() {} }",
    );

    let store = ws.scan();
    let roles = project_roles(&store);
    assert_eq!(
        roles.get("CodeExplorer.OntologyGen").map(Vec::as_slice),
        Some(&["CliTool".to_owned()][..])
    );
}

#[test]
fn script_project_parser_does_not_treat_ts_or_js_as_scripts() {
    let ws = TempWorkspace::new("ent_scripts");
    ws.write("loose/helper.ts", "export const x = 1;");
    ws.write("loose/util.js", "module.exports = {};");
    ws.write("scripts/deploy.sh", "#!/usr/bin/env bash\necho ok\n");

    let store = ws.scan();
    let projs = query_strings(&store, "MATCH (p:Project) RETURN p.name");
    assert!(
        !projs.iter().any(|n| n == "helper.ts" || n == "util.js"),
        "TS/JS files must not spawn standalone script projects: {projs:?}"
    );
}

// ============================================================================
// ProjectRoleDetectorTests (14..25)
// ============================================================================

#[test]
fn detect_role_identifies_test_projects() {
    let ws = TempWorkspace::new("role_tests");
    ws.write(
        "tests/Orders.Tests/Orders.Tests.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="nunit" Version="4.0.0" /></ItemGroup></Project>"#,
    );
    ws.write("tests/Orders.Tests/OrderTests.cs", "public class OrderTests {}");
    ws.write(
        "apps/frontend/test/package.json",
        r#"{"name": "frontend-test", "devDependencies": {"jest": "^29.0.0"}}"#,
    );
    ws.write("apps/frontend/test/app.test.ts", "test('ok', () => {});");

    let store = ws.scan();
    let roles = project_roles(&store);
    assert_eq!(roles.get("Orders.Tests").map(Vec::as_slice), Some(&["TestSuite".to_owned()][..]));
    assert_eq!(roles.get("frontend-test").map(Vec::as_slice), Some(&["TestSuite".to_owned()][..]));
}

#[test]
fn detect_role_identifies_frontend_apps() {
    let ws = TempWorkspace::new("role_fe");
    ws.write(
        "apps/web-app/package.json",
        r#"{"name": "web-app", "dependencies": {"react": "^18.0.0", "react-dom": "^18.0.0"}}"#,
    );
    ws.write("apps/web-app/vite.config.ts", "export default {};");
    ws.write("apps/web-app/App.tsx", "export const App = () => <div />;");

    let store = ws.scan();
    let roles = project_roles(&store);
    assert_eq!(roles.get("web-app").map(Vec::as_slice), Some(&["App".to_owned()][..]));
}

#[test]
fn detect_role_identifies_shared_libraries() {
    let ws = TempWorkspace::new("role_libs");
    ws.write(
        "libs/common-contracts/package.json",
        r#"{"name": "common-contracts", "main": "dist/index.js", "types": "dist/index.d.ts"}"#,
    );
    ws.write("libs/common-contracts/OrderDto.ts", "export interface OrderDto { id: string; }");
    ws.write(
        "src/Core/Domain/MyApp.Domain.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write("src/Core/Domain/User.cs", "public class User {}");

    let store = ws.scan();
    let roles = project_roles(&store);
    assert_eq!(roles.get("common-contracts").map(Vec::as_slice), Some(&["Library".to_owned()][..]));
    assert_eq!(roles.get("MyApp.Domain").map(Vec::as_slice), Some(&["Library".to_owned()][..]));
}

#[test]
fn detect_role_identifies_workers_and_cli_tools() {
    let ws = TempWorkspace::new("role_wk_cli");
    ws.write(
        "services/email-worker/email-worker.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Worker"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write("services/email-worker/Program.cs", "Host.CreateDefaultBuilder(args).Build().Run();");
    ws.write(
        "tools/db-migrator-cli/package.json",
        r#"{"name": "db-migrator-cli", "bin": {"migrator": "./index.js"}}"#,
    );
    ws.write("tools/db-migrator-cli/index.ts", "console.log('migrate');");

    let store = ws.scan();
    let roles = project_roles(&store);
    assert_eq!(roles.get("email-worker").map(Vec::as_slice), Some(&["Worker".to_owned()][..]));
    assert_eq!(roles.get("db-migrator-cli").map(Vec::as_slice), Some(&["CliTool".to_owned()][..]));
}

#[test]
fn detect_role_identifies_database_migrations() {
    let ws = TempWorkspace::new("role_dbmig");
    ws.write("db/migrations/V1__init.sql", "CREATE TABLE users (id INT);");
    let store = ws.scan();
    let projs = query_strings(&store, "MATCH (p:Project) RETURN p.name");
    assert!(!projs.is_empty());
}

#[test]
fn detect_role_defaults_to_service_for_microservices_and_apis() {
    let ws = TempWorkspace::new("role_svc");
    ws.write(
        "services/order-service/package.json",
        r#"{"name": "order-service", "dependencies": {"express": "^4.18.0", "pg": "^8.11.0"}}"#,
    );
    ws.write(
        "services/order-service/server.ts",
        "import express from 'express'; const app = express(); app.get('/orders', () => {});",
    );
    let store = ws.scan();
    let roles = project_roles(&store);
    assert_eq!(roles.get("order-service").map(Vec::as_slice), Some(&["Service".to_owned()][..]));
}

#[test]
fn detect_role_identifies_angular_libraries_and_secondary_entry_points() {
    let ws = TempWorkspace::new("role_ng_lib");
    ws.write(
        "fe/projects/ui/package.json",
        r#"{"name": "@atsystems/ui", "main": "bundles/ui.umd.js", "types": "ui.d.ts"}"#,
    );
    ws.write("fe/projects/ui/ng-package.json", "{}");
    ws.write(
        "fe/projects/ui/src/lib/button/button.component.ts",
        "export class ButtonComponent {}",
    );

    let store = ws.scan();
    let roles = project_roles(&store);
    assert_eq!(
        roles.get("@atsystems/ui").or_else(|| roles.get("ui")).map(Vec::as_slice),
        Some(&["Library".to_owned()][..])
    );
}

#[test]
fn detect_role_does_not_classify_backend_service_with_jest_as_test_project() {
    let ws = TempWorkspace::new("role_bff_jest");
    ws.write(
        "services/bff/package.json",
        r#"{"name": "bff", "dependencies": {"@nestjs/core": "^10.0.0"}, "devDependencies": {"jest": "^29.0.0", "@types/jest": "^29.0.0", "supertest": "^6.0.0"}}"#,
    );
    ws.write(
        "services/bff/app.controller.ts",
        "import { Controller, Get } from '@nestjs/common'; @Controller('bff') export class AppController { @Get() ok() {} }",
    );
    ws.write("services/bff/app.controller.spec.ts", "it('works', () => {});");

    let store = ws.scan();
    let roles = project_roles(&store);
    assert_eq!(roles.get("bff").map(Vec::as_slice), Some(&["Service".to_owned()][..]));
}

#[test]
fn detect_role_uses_explicit_manifest_evidence() {
    let ws = TempWorkspace::new("role_explicit");
    ws.write(
        "packages/auth/package.json",
        r#"{"name": "auth", "main": "dist/index.js", "types": "dist/index.d.ts"}"#,
    );
    ws.write("packages/auth/index.ts", "export const auth = true;");
    ws.write(
        "tools/runner/package.json",
        r#"{"name": "runner", "bin": {"runner": "./index.js"}}"#,
    );
    ws.write("tools/runner/index.ts", "console.log('run');");
    ws.write(
        "services/queue/queue.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Worker"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write("services/queue/Program.cs", "Host.CreateDefaultBuilder(args).Build().Run();");

    let store = ws.scan();
    let roles = project_roles(&store);
    assert_eq!(roles.get("auth").map(Vec::as_slice), Some(&["Library".to_owned()][..]));
    assert_eq!(roles.get("runner").map(Vec::as_slice), Some(&["CliTool".to_owned()][..]));
    assert_eq!(roles.get("queue").map(Vec::as_slice), Some(&["Worker".to_owned()][..]));
}

#[test]
fn typescript_manifest_nestjs_library_without_publish_config_stays_library() {
    let ws = TempWorkspace::new("role_nest_lib");
    ws.write(
        "src/integrations/libs/stage-worker-listener-nest/package.json",
        r#"{
          "name": "@org/stage-worker-listener-nest",
          "version": "3.0.4",
          "main": "lib/index.js",
          "types": "lib/index.d.ts",
          "scripts": {"build": "tsc --project tsconfig.json", "test": "jest"},
          "peerDependencies": {"@nestjs/common": "^10.0.0", "rxjs": "^7.8.1"},
          "devDependencies": {"@nestjs/core": "^10.0.0"},
          "dependencies": {"@google-cloud/pubsub": "^4.9.0"}
        }"#,
    );
    ws.write(
        "src/integrations/libs/stage-worker-listener-nest/src/index.ts",
        "export class StageListenerModule {}",
    );

    let store = ws.scan();
    let roles = project_roles(&store);
    let r = roles
        .get("stage-worker-listener-nest")
        .or_else(|| roles.get("@org/stage-worker-listener-nest"));
    assert_eq!(r.map(Vec::as_slice), Some(&["Library".to_owned()][..]));
}

#[test]
fn typescript_manifest_minimal_express_app_with_main_only_stays_service() {
    let ws = TempWorkspace::new("role_express_min");
    ws.write(
        "src/services/minimal-api/package.json",
        r#"{"name": "minimal-api", "version": "1.0.0", "main": "index.js", "dependencies": {"express": "^4.18.0"}}"#,
    );
    ws.write(
        "src/services/minimal-api/index.js",
        "const express = require('express'); const app = express(); app.get('/ping', (_, res) => res.send('pong'));",
    );

    let store = ws.scan();
    let roles = project_roles(&store);
    assert_eq!(roles.get("minimal-api").map(Vec::as_slice), Some(&["Service".to_owned()][..]));
}

#[test]
fn register_package_alias_test_project_does_not_overwrite_production_library() {
    let ws = TempWorkspace::new("role_pkg_alias");
    ws.write(
        "src/integrations/libs/listener-nest/package.json",
        r#"{"name": "@atsorganization/ats-lib-listener-nest", "main": "dist/index.js", "types": "dist/index.d.ts"}"#,
    );
    ws.write(
        "src/integrations/libs/listener-nest/index.ts",
        "export const prod = true;",
    );
    ws.write(
        "test/src/integrations/libs/listener-nest/package.json",
        r#"{"name": "@atsorganization/ats-lib-listener-nest", "main": "dist/index.js"}"#,
    );
    ws.write(
        "test/src/integrations/libs/listener-nest/index.ts",
        "export const fakeTestCopy = true;",
    );
    ws.write(
        "src/services/consumer/package.json",
        r#"{"name": "consumer", "dependencies": {"@atsorganization/ats-lib-listener-nest": "^1.0.0"}}"#,
    );
    ws.write("src/services/consumer/index.ts", "console.log('hi');");

    let store = ws.scan();
    let targets = query_strings(
        &store,
        "MATCH (c:Project {name: 'consumer'})-[:DEPENDS_ON]->(t:Project) RETURN t.path",
    );
    assert!(
        targets.iter().any(|p| p.starts_with("src/integrations/libs/listener-nest")),
        "consumer must bind to production library, not test copy: {targets:?}"
    );
    assert!(
        !targets.iter().any(|p| p.starts_with("test/")),
        "consumer must NOT bind to test copy: {targets:?}"
    );
}

// ============================================================================
// ProjectLayerClassifierTests (26..34)
// ============================================================================

#[test]
fn classify_categorizes_monorepo_projects_into_clean_layers() {
    let ws = TempWorkspace::new("layer_mono");
    ws.write(
        "cli/src/UI/CodeExplorer/CodeExplorer.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><OutputType>Exe</OutputType><TargetFramework>net10.0</TargetFramework></PropertyGroup><ItemGroup><ProjectReference Include="..\..\Core\CodeExplorer.Core\CodeExplorer.Core.csproj" /></ItemGroup></Project>"#,
    );
    ws.write("cli/src/UI/CodeExplorer/Program.cs", "class Program { static void Main() {} }");
    ws.write(
        "cli/src/Core/CodeExplorer.Core/CodeExplorer.Core.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup><ItemGroup><ProjectReference Include="..\..\Cypher\CodeExplorer.Cypher\CodeExplorer.Cypher.csproj" /></ItemGroup></Project>"#,
    );
    ws.write("cli/src/Core/CodeExplorer.Core/Engine.cs", "public class Engine {}");
    ws.write(
        "cli/src/Cypher/CodeExplorer.Cypher/CodeExplorer.Cypher.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write("cli/src/Cypher/CodeExplorer.Cypher/Parser.cs", "public class Parser {}");
    ws.write(
        "cli/tests/CodeExplorer.Tests/CodeExplorer.Tests.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup><ItemGroup><PackageReference Include="nunit" Version="4.0.0" /><ProjectReference Include="..\..\src\UI\CodeExplorer\CodeExplorer.csproj" /></ItemGroup></Project>"#,
    );
    ws.write("cli/tests/CodeExplorer.Tests/Tests.cs", "public class Tests {}");

    let _store = ws.scan();
    let layers = ws.tiers_layers();
    assert_eq!(layers.get("CodeExplorer").map(String::as_str), Some("Ingress"));
    assert_eq!(layers.get("CodeExplorer.Core").map(String::as_str), Some("Components"));
    assert_eq!(layers.get("CodeExplorer.Cypher").map(String::as_str), Some("Components"));
}

#[test]
fn classify_categorizes_microservices_into_ingress_components_egress_foundation() {
    let ws = TempWorkspace::new("layer_ms");
    ws.write(
        "src/services/bff/package.json",
        r#"{"name": "bff", "dependencies": {"@acme/bundle": "^1.0.0", "@nestjs/core": "^10.0.0"}}"#,
    );
    ws.write("src/services/bff/main.ts", "import { Controller, Get } from '@nestjs/common'; @Controller('bff') export class Bff { @Get() ok() {} }");
    ws.write(
        "src/services/bundle/package.json",
        r#"{"name": "@acme/bundle", "dependencies": {"@acme/library": "^1.0.0", "@nestjs/core": "^10.0.0"}}"#,
    );
    ws.write("src/services/bundle/main.ts", "import { Controller, Get } from '@nestjs/common'; @Controller('bundle') export class Bundle { @Get() ok() {} }");
    ws.write(
        "src/services/bundle-update-adapter/package.json",
        r#"{"name": "bundle-update-adapter", "dependencies": {"axios": "^1.0.0"}}"#,
    );
    ws.write("src/services/bundle-update-adapter/push.ts", "import axios from 'axios'; export function push() { return axios.post('https://partner.example.com/update'); }");
    ws.write(
        "src/services/library/package.json",
        r#"{"name": "@acme/library", "main": "dist/index.js", "types": "dist/index.d.ts"}"#,
    );
    ws.write("src/services/library/index.ts", "export const lib = 1;");

    let _store = ws.scan();
    let layers = ws.tiers_layers();
    assert_eq!(layers.get("bff").map(String::as_str), Some("Ingress"));
    assert_eq!(layers.get("bundle-update-adapter").map(String::as_str), Some("Egress"));
    assert_eq!(layers.get("library").map(String::as_str), Some("Storage & Foundation"));
}

#[test]
fn classify_prioritizes_libraries_over_ingress_and_egress() {
    let ws = TempWorkspace::new("layer_libs_prio");
    ws.write(
        "fe/projects/ui/src/lib/button/package.json",
        r#"{"name": "button", "main": "dist/index.js", "types": "dist/index.d.ts"}"#,
    );
    ws.write("fe/projects/ui/src/lib/button/index.ts", "export const Btn = 1;");
    ws.write(
        "integrations/libs/common-nest/package.json",
        r#"{"name": "common-nest", "main": "dist/index.js", "types": "dist/index.d.ts"}"#,
    );
    ws.write("integrations/libs/common-nest/index.ts", "export const Common = 1;");

    let _store = ws.scan();
    let layers = ws.tiers_layers();
    assert_eq!(layers.get("button").map(String::as_str), Some("Storage & Foundation"));
    assert_eq!(layers.get("common-nest").map(String::as_str), Some("Storage & Foundation"));
}

#[test]
fn classify_categorizes_workers_as_components() {
    let ws = TempWorkspace::new("layer_workers");
    ws.write(
        "src/services/orders-worker/orders-worker.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Worker"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write("src/services/orders-worker/Program.cs", "Host.CreateDefaultBuilder(args).Build().Run();");
    ws.write(
        "src/services/adhub-cf-worker/wrangler.toml",
        "name = \"adhub-cf-worker\"\nmain = \"index.ts\"\n",
    );
    ws.write("src/services/adhub-cf-worker/index.ts", "export default { queue() {} };");

    let _store = ws.scan();
    let layers = ws.tiers_layers();
    assert_eq!(layers.get("orders-worker").map(String::as_str), Some("Components"));
    assert_eq!(layers.get("adhub-cf-worker").map(String::as_str), Some("Components"));
}

#[test]
fn classify_categorizes_integration_services_as_egress() {
    let ws = TempWorkspace::new("layer_egress");
    ws.write(
        "src/services/integration-service-bundle-cpm/package.json",
        r#"{"name": "integration-service-bundle-cpm", "dependencies": {"axios": "^1.0.0"}}"#,
    );
    ws.write(
        "src/services/integration-service-bundle-cpm/index.ts",
        "import axios from 'axios'; export function sync() { return axios.post('https://partner.example.com/cpm'); }",
    );

    let _store = ws.scan();
    let layers = ws.tiers_layers();
    assert_eq!(
        layers.get("integration-service-bundle-cpm").map(String::as_str),
        Some("Egress")
    );
}

#[test]
fn classify_strict_in_degree_zero_does_not_default_to_ingress_for_backend_services() {
    let ws = TempWorkspace::new("layer_indeg0");
    ws.write(
        "src/services/ATSAnalyticsDepartment/package.json",
        r#"{"name": "ATSAnalyticsDepartment", "dependencies": {"@nestjs/core": "^10.0.0", "pg": "^8.11.0"}}"#,
    );
    ws.write(
        "src/services/ATSAnalyticsDepartment/app.ts",
        r#"
import { Controller, Get } from '@nestjs/common';
import { Pool } from 'pg';
const pool = new Pool();
@Controller('analytics')
export class AnalyticsController {
    @Get() async load() { return pool.query('SELECT * FROM metrics'); }
}
"#,
    );

    let _store = ws.scan();
    let layers = ws.tiers_layers();
    assert_eq!(
        layers.get("ATSAnalyticsDepartment").map(String::as_str),
        Some("Components")
    );
}

#[test]
fn classify_evaluates_evidence_matrix_accurately() {
    let ws = TempWorkspace::new("layer_matrix");
    ws.write(
        "src/tools/DataMigrator/package.json",
        r#"{"name": "DataMigrator", "bin": {"migrate": "./cli.js"}}"#,
    );
    ws.write("src/tools/DataMigrator/cli.ts", "console.log('migrate');");
    ws.write(
        "src/adapters/StripeClientAdapter/package.json",
        r#"{"name": "StripeClientAdapter", "dependencies": {"axios": "^1.0.0"}}"#,
    );
    ws.write(
        "src/adapters/StripeClientAdapter/client.ts",
        "import axios from 'axios'; export function charge() { return axios.post('https://api.stripe.com/v1/charges'); }",
    );
    ws.write(
        "src/contracts/package.json",
        r#"{"name": "CommonContracts", "main": "dist/index.js", "types": "dist/index.d.ts"}"#,
    );
    ws.write("src/contracts/index.ts", "export interface Contract {}");

    let _store = ws.scan();
    let layers = ws.tiers_layers();
    assert_eq!(layers.get("DataMigrator").map(String::as_str), Some("Ingress"));
    assert_eq!(layers.get("StripeClientAdapter").map(String::as_str), Some("Egress"));
    assert_eq!(layers.get("CommonContracts").map(String::as_str), Some("Storage & Foundation"));
}

#[test]
fn classify_ats_architecture_ui_libraries_schedulers_microservices() {
    let ws = TempWorkspace::new("layer_ats");
    ws.write(
        "fe/projects/ui/src/lib/inputtext/package.json",
        r#"{"name": "inputtext", "main": "dist/index.js", "types": "dist/index.d.ts"}"#,
    );
    ws.write("fe/projects/ui/src/lib/inputtext/index.ts", "export class InputText {}");
    ws.write(
        "fe/projects/customer-portal/package.json",
        r#"{"name": "customer-portal", "dependencies": {"react": "^18.0.0", "react-dom": "^18.0.0"}}"#,
    );
    ws.write("fe/projects/customer-portal/vite.config.ts", "export default {};");
    ws.write("fe/projects/customer-portal/App.tsx", "export const App = () => <div />;");
    ws.write(
        "internal-service-journal/package.json",
        r#"{"name": "internal-service-journal", "dependencies": {"@nestjs/core": "^10.0.0"}}"#,
    );
    ws.write(
        "internal-service-journal/app.ts",
        "import { Controller, Get } from '@nestjs/common'; @Controller('journal') export class J { @Get() list() {} }",
    );
    ws.write(
        "integration-service-nrt/package.json",
        r#"{"name": "integration-service-nrt", "dependencies": {"axios": "^1.0.0"}}"#,
    );
    ws.write(
        "integration-service-nrt/index.ts",
        "import axios from 'axios'; export function push() { return axios.post('https://external.example.com/nrt'); }",
    );

    let _store = ws.scan();
    let layers = ws.tiers_layers();
    assert_eq!(layers.get("inputtext").map(String::as_str), Some("Storage & Foundation"));
    assert_eq!(layers.get("customer-portal").map(String::as_str), Some("Ingress"));
    assert_eq!(layers.get("internal-service-journal").map(String::as_str), Some("Components"));
    assert_eq!(layers.get("integration-service-nrt").map(String::as_str), Some("Egress"));
}

#[test]
fn classify_opentelemetry_demo_internal_services_and_tools() {
    let ws = TempWorkspace::new("layer_otel");
    ws.write(
        "src/frontend/package.json",
        r#"{"name": "frontend", "dependencies": {"next": "^14.0.0", "react": "^18.0.0"}}"#,
    );
    ws.write("src/frontend/next.config.js", "module.exports = {};");
    ws.write("src/frontend/pages/index.tsx", "export default function Page() { return <div />; }");
    ws.write(
        "src/checkout/go.mod",
        "module otel/checkout\n\ngo 1.22\nrequire google.golang.org/grpc v1.60.0\n",
    );
    ws.write("src/checkout/main.go", "package main\nfunc main() {}");
    ws.write(
        "src/ad/build.gradle",
        "plugins { id 'org.springframework.boot' version '3.2.0' }\n",
    );
    ws.write(
        "src/ad/src/main/java/AdService.java",
        "public class AdService {}",
    );

    let _store = ws.scan();
    let layers = ws.tiers_layers();
    assert_eq!(layers.get("frontend").map(String::as_str), Some("Ingress"));
    assert_eq!(layers.get("checkout").map(String::as_str), Some("Components"));
    assert_eq!(layers.get("ad").map(String::as_str), Some("Components"));
}
