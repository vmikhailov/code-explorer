//! Tier-5 cross-ecosystem DEPENDS_ON isolation, SERVICE_CALL refinements, Leiden clustering,
//! Personalized PageRank subgraph slicing, and Layer 1 discovery scale tests
//! ported from `code-explorer-cs/cli/tests/CodeExplorer.Tests/CrossRepoDependsOnAndSubgraphTests.cs` (6 tests).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};
use std::time::Instant;

use ce_analysis::AnalysisService;
use ce_http_server::routes::ServerContext;
use ce_http_server::views::{ViewQueryOptions, build_view_graph_with_opts};
use ce_indexing::discovery::discover_workspace;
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
            "ce2_t5_xrepo_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).expect("create temp ws");
        let db = base.join(".ce").join("graph.db");
        std::fs::create_dir_all(db.parent().expect("db parent")).expect("create .ce dir");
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

    fn domain_view(&self, expanded: Vec<String>) -> serde_json::Value {
        let ctx = ServerContext {
            workspace_root: self.root.clone(),
            db_path: Some(self.db.clone()),
            version: "2.0.0-test".to_owned(),
            parsers: Arc::clone(&ENV.parsers),
        };
        build_view_graph_with_opts(
            &ctx,
            &ViewQueryOptions {
                view: "domain",
                scope: None,
                include_libs: true,
                shared_databases_only: false,
                clustered: Some(true),
                expanded_clusters: expanded,
                ..Default::default()
            },
        )
        .expect("build domain view")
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

fn query_rows(store: &GraphStore, cypher: &str) -> Vec<Vec<serde_json::Value>> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
}

fn query_count(store: &GraphStore, cypher: &str) -> i64 {
    let rows = query_rows(store, cypher);
    rows.first()
        .and_then(|r| r.first())
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
}

// ============================================================================
// 1. CrossEcosystemDependsOn_ScopedNpmAndGenericShortNames_ProduceZeroCrossLanguageEdges
// ============================================================================
#[test]
fn cross_ecosystem_depends_on_scoped_npm_and_short_names_zero_cross_lang_edges() {
    let ws = TempWorkspace::new("xeco");
    // 1. Java multi-module repo
    ws.write(
        "shared-commons-data/settings.gradle.kts",
        "rootProject.name = \"shared-commons-data\"\ninclude(\":core\", \":common\")\n",
    );
    ws.write(
        "shared-commons-data/core/build.gradle.kts",
        "plugins { `java-library` }\ngroup = \"com.acme.commons\"\nversion = \"1.0.0\"\n",
    );
    ws.write(
        "shared-commons-data/core/src/main/java/com/acme/core/CoreEntity.java",
        "package com.acme.core; public class CoreEntity {}\n",
    );
    ws.write(
        "shared-commons-data/common/build.gradle.kts",
        "plugins { `java-library` }\ngroup = \"com.acme.commons\"\nversion = \"1.0.0\"\n",
    );
    ws.write(
        "shared-commons-data/common/src/main/java/com/acme/common/CommonUtil.java",
        "package com.acme.common; public class CommonUtil {}\n",
    );

    // 2. C# project nested under .../src
    ws.write(
        "gateway-api-registry/actions/arm_creator/src/ArmCreator.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "gateway-api-registry/actions/arm_creator/src/Program.cs",
        "namespace Arm; public class Builder {}",
    );

    // 3. TS shared library
    ws.write("web-portal-utils/requirements.txt", "mkdocs==1.6.0\n");
    ws.write(
        "web-portal-utils/package.json",
        r#"{"name": "@acme/web-portal-utils", "version": "1.2.0", "main": "dist/index.js", "types": "dist/index.d.ts"}"#,
    );
    ws.write("web-portal-utils/tsconfig.json", r#"{"compilerOptions":{"strict":true}}"#);
    ws.write(
        "web-portal-utils/src/index.ts",
        "export const formatPortalName = (s: string) => s.trim();\n",
    );

    // 4. TS portal depending on @actions/core + @nestjs/common + @acme/web-portal-utils
    ws.write(
        "web-portal-app/package.json",
        r#"{
          "name": "@acme/web-portal-app",
          "version": "1.0.0",
          "dependencies": {
            "@actions/core": "^1.10.1",
            "@nestjs/common": "^10.0.0",
            "@acme/web-portal-utils": "^1.2.0"
          }
        }"#,
    );
    ws.write("web-portal-app/tsconfig.json", r#"{"compilerOptions":{"strict":true}}"#);
    ws.write(
        "web-portal-app/src/main.tsx",
        "import { formatPortalName } from '@acme/web-portal-utils';\nexport const title = formatPortalName('Portal');\n",
    );

    // 5. Python repo with generic package names colliding with folder names 'core'/'src'
    ws.write(
        "order-optimizer-py/requirements.txt",
        "core==0.1.0\nsrc==0.1.0\ncommon==0.1.0\n",
    );
    ws.write("order-optimizer-py/app/solver.py", "def solve():\n    return 42\n");

    let store = ws.scan();

    let cross_lang = query_count(
        &store,
        "MATCH (a:Project)-[:DEPENDS_ON]->(b:Project) WHERE a.ecosystem <> b.ecosystem RETURN count(*) AS cnt",
    );
    assert_eq!(cross_lang, 0, "must have ZERO cross-ecosystem Project DEPENDS_ON edges");

    let core_inbound_from_ts = query_count(
        &store,
        "MATCH (ts:Project)-[:DEPENDS_ON]->(j:Project {name: 'core'}) WHERE ts.ecosystem IN ['js', 'ts', 'typescript', 'javascript'] RETURN count(*) AS cnt",
    );
    assert_eq!(core_inbound_from_ts, 0);

    let same_eco = query_rows(
        &store,
        "MATCH (a:Project)-[:DEPENDS_ON]->(b:Project) WHERE a.name CONTAINS 'web-portal-app' AND b.name CONTAINS 'web-portal-utils' RETURN a.name, b.name",
    );
    assert_eq!(
        same_eco.len(),
        1,
        "expected same-ecosystem DEPENDS_ON edge web-portal-app -> web-portal-utils, got: {same_eco:?}"
    );
}

// ============================================================================
// 2. CrossRepoHttpCalls_SeparateServiceCallFromDependsOn_AndRejectGenericRoutes
// ============================================================================
#[test]
fn cross_repo_http_calls_separate_service_call_from_depends_on_and_reject_generic_routes() {
    let ws = TempWorkspace::new("xhttp");
    ws.write(
        "auth-iam-realm-service/settings.gradle.kts",
        "rootProject.name = \"auth-iam-realm-service\"\ninclude(\":realm-web\", \":cucumber-tests\")\n",
    );
    ws.write(
        "auth-iam-realm-service/realm-web/build.gradle.kts",
        "plugins { id(\"org.springframework.boot\") version \"3.3.0\" }\ndependencies { implementation(\"org.springframework.boot:spring-boot-starter-web\") }\n",
    );
    ws.write(
        "auth-iam-realm-service/realm-web/src/main/java/com/acme/realm/RealmController.java",
        r#"
package com.acme.realm;
import org.springframework.web.bind.annotation.*;
@RestController
public class RealmController {
    @GetMapping("/health")
    public String health() { return "ok"; }
    @GetMapping("/realms/{id}")
    public String getRealm(@PathVariable String id) { return id; }
}
"#,
    );
    ws.write(
        "auth-iam-realm-service/cucumber-tests/build.gradle.kts",
        "dependencies { testImplementation(\"io.cucumber:cucumber-java:7.0.0\") }\n",
    );
    ws.write(
        "auth-iam-realm-service/cucumber-tests/src/test/java/com/acme/bdd/Steps.java",
        "package com.acme.bdd; public class Steps {}\n",
    );

    ws.write(
        "ai-agent-registry/pyproject.toml",
        "[project]\nname = \"ai-agent-registry\"\nversion = \"0.1.0\"\ndependencies = [\"fastapi\"]\n",
    );
    ws.write(
        "ai-agent-registry/server.py",
        r#"
from fastapi import FastAPI
app = FastAPI()

@app.get("/health")
def health():
    return {"status": "ok"}

@app.get("/realms/{realm_id}")
def get_realm(realm_id: str):
    return {"realm": realm_id}

@app.post("/api/v1/agents/register")
def register_agent():
    return {"status": "registered"}
"#,
    );

    ws.write(
        "forecast-engine-svc/pyproject.toml",
        "[project]\nname = \"forecast-engine-svc\"\nversion = \"0.1.0\"\ndependencies = [\"requests\"]\n",
    );
    ws.write(
        "forecast-engine-svc/client.py",
        r#"
import requests

def probe_generic(base_url):
    requests.get("http://localhost:8080/health")
    requests.get("http://localhost:8080/realms/default")

def register():
    return requests.post("http://ai-agent-registry/api/v1/agents/register")
"#,
    );

    let store = ws.scan();

    let all_deps = query_count(&store, "MATCH (a:Project)-[:DEPENDS_ON]->(b:Project) RETURN count(*)");
    assert_eq!(all_deps, 0, "runtime HTTP calls must not emit DEPENDS_ON");

    let false_realm = query_count(
        &store,
        "MATCH (a:Project {name: 'forecast-engine-svc'})-[:SERVICE_CALL]->(b:Project {name: 'realm-web'}) RETURN count(*)",
    );
    assert_eq!(false_realm, 0, "generic /health or /realms/default must not link to realm-web");

    let valid_agent = query_rows(
        &store,
        "MATCH (a:Project {name: 'forecast-engine-svc'})-[:SERVICE_CALL]->(b:Project {name: 'ai-agent-registry'}) RETURN a.name, b.name",
    );
    assert_eq!(
        valid_agent.len(),
        1,
        "explicit host ai-agent-registry must emit SERVICE_CALL: {valid_agent:?}"
    );
}

// ============================================================================
// 3. SubgraphService_CoarsensHierarchy_SeparatesHubsWithLeiden_AndSlicesViaPpr
// ============================================================================
#[test]
fn subgraph_service_coarsens_hierarchy_separates_hubs_with_leiden_and_slices_via_ppr() {
    let ws = TempWorkspace::new("subgraph_leiden");

    let write_ts = |folder: &str, pkg: &str, deps: &[&str], is_lib: bool| {
        let deps_json = deps
            .iter()
            .map(|d| format!("\"{d}\": \"^1.0.0\""))
            .collect::<Vec<_>>()
            .join(", ");
        let main_fields = if is_lib {
            "\"main\": \"dist/index.js\", \"types\": \"dist/index.d.ts\","
        } else {
            ""
        };
        ws.write(
            &format!("{folder}/package.json"),
            &format!(
                r#"{{
                  "name": "{pkg}",
                  "version": "1.0.0",
                  {main_fields}
                  "dependencies": {{ {deps_json} }}
                }}"#
            ),
        );
        ws.write(&format!("{folder}/tsconfig.json"), r#"{"compilerOptions":{"strict":true}}"#);
        ws.write(&format!("{folder}/src/index.ts"), &format!("export const id = '{folder}';\n"));
    };

    write_ts("shared-telemetry-sdk", "@acme/shared-telemetry-sdk", &[], true);
    write_ts("web-portal-utils", "@acme/web-portal-utils", &["@acme/shared-telemetry-sdk"], true);
    write_ts("web-portal-app", "@acme/web-portal-app", &["@acme/web-portal-utils", "@acme/shared-telemetry-sdk"], false);
    write_ts("web-portal-dashboard", "@acme/web-portal-dashboard", &["@acme/web-portal-utils", "@acme/shared-telemetry-sdk"], false);

    ws.write(
        "auth-iam-realm-service/settings.gradle.kts",
        "rootProject.name = \"auth-iam-realm-service\"\ninclude(\":service\", \":core:db\")\n",
    );
    ws.write(
        "auth-iam-realm-service/core/db/build.gradle.kts",
        "plugins { `java-library` }\ngroup = \"com.acme.iam\"\nversion = \"1.0.0\"\n",
    );
    ws.write(
        "auth-iam-realm-service/core/db/src/main/java/com/acme/RealmStore.java",
        "package com.acme; public class RealmStore {}\n",
    );
    ws.write(
        "auth-iam-realm-service/service/build.gradle.kts",
        "plugins { id(\"org.springframework.boot\") version \"3.3.0\" }\ngroup = \"com.acme.iam\"\nversion = \"1.0.0\"\ndependencies { implementation(project(\":core:db\")) }\n",
    );
    ws.write(
        "auth-iam-realm-service/service/src/main/java/com/acme/App.java",
        "package com.acme; public class App { public static void main(String[] a) {} }\n",
    );

    ws.write(
        "auth-iam-common-lib/pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
          <groupId>com.acme.iam</groupId><artifactId>iam-common</artifactId><version>1.0.0</version>
        </project>"#,
    );
    ws.write(
        "auth-iam-common-lib/src/main/java/com/acme/Common.java",
        "package com.acme; public class Common {}\n",
    );

    ws.write(
        "auth-iam-job-service/pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
          <groupId>com.acme.iam</groupId><artifactId>iam-job-service</artifactId><version>1.0.0</version>
          <dependencies><dependency><groupId>com.acme.iam</groupId><artifactId>iam-common</artifactId><version>1.0.0</version></dependency></dependencies>
        </project>"#,
    );
    ws.write(
        "auth-iam-job-service/src/main/java/com/acme/JobApp.java",
        "package com.acme; public class JobApp { public static void main(String[] a) {} }\n",
    );

    ws.write("ops-standalone-cli/go.mod", "module company.internal/ops-standalone-cli\n\ngo 1.22\n");
    ws.write("ops-standalone-cli/main.go", "package main\nfunc main() {}\n");

    let store = ws.scan();
    let svc = AnalysisService::new(&store);

    let report = svc
        .partition_workspace_clusters(None, 1.0, 0.20, None)
        .expect("partition clusters");
    assert!(
        report.platform_hubs.iter().any(|h| h.name.contains("shared-telemetry-sdk")),
        "expected shared-telemetry-sdk in platform_hubs: {:?}",
        report.platform_hubs
    );
    assert!(
        report.standalone_units.iter().any(|u| u.contains("ops-standalone-cli")),
        "expected ops-standalone-cli in standalone_units: {:?}",
        report.standalone_units
    );

    let slice = svc
        .slice_workspace_subgraph(&["web-portal-app".to_owned()], 3, 0.85)
        .expect("slice subgraph");
    assert_eq!(slice.selected_units.len(), 3, "expected 3 selected units: {:?}", slice.selected_units);
    assert!(slice.selected_units[0].is_seed);
    assert!(
        slice.selected_units.iter().any(|s| s.name.contains("web-portal-utils")),
        "expected web-portal-utils in PPR slice: {:?}",
        slice.selected_units
    );
    assert!(
        !slice.selected_units.iter().any(|s| s.name.contains("auth-iam-job-service")),
        "auth-iam-job-service must not leak into TS slice: {:?}",
        slice.selected_units
    );
}

// ============================================================================
// 4. Layer1Scale_15kDirectories_And_100ScopedGitIgnores_CompletesFast
// ============================================================================
#[test]
fn layer1_scale_100_scoped_gitignores_completes_under_2s() {
    let ws = TempWorkspace::new("l1_scale");
    for r in 0..100 {
        let mut ignore = String::new();
        for p in 0..40 {
            ignore.push_str(&format!("*.gen-{p}.ts\n"));
        }
        ignore.push_str("!keep.gen-0.ts\n");
        ws.write(&format!("repo-{r:03}/.gitignore"), &ignore);
        ws.write(&format!("repo-{r:03}/src/keep.gen-0.ts"), "export const keep = 1;\n");
        ws.write(&format!("repo-{r:03}/src/foo.gen-5.ts"), "export const drop = 1;\n");
        ws.write(&format!("repo-{r:03}/src/comp.tsx"), "export const comp = 1;\n");
    }

    let opts = IndexOptions::new(&ws.root, &ws.db);
    let t0 = Instant::now();
    let res = discover_workspace(&opts, &ENV.parsers, None).expect("discover workspace");
    let elapsed = t0.elapsed();

    let gen5_kept = res.files.iter().filter(|f| f.rel_path.ends_with("foo.gen-5.ts")).count();
    let keep0_kept = res.files.iter().filter(|f| f.rel_path.ends_with("keep.gen-0.ts")).count();
    let comp_kept = res.files.iter().filter(|f| f.rel_path.ends_with("comp.tsx")).count();

    assert_eq!(gen5_kept, 0, "foo.gen-5.ts must be ignored across all 100 repos");
    assert_eq!(keep0_kept, 100, "!keep.gen-0.ts must be reincluded across all 100 repos");
    assert_eq!(comp_kept, 100, "comp.tsx must be kept across all 100 repos");
    assert!(
        elapsed.as_millis() < 2000,
        "100-repo scoped gitignore walk took {}ms",
        elapsed.as_millis()
    );
}

// ============================================================================
// 5. SubgraphAndServiceCallRefinements_RejectNonCallableTargets_FilterSharedTableNoise_AndPurgeLocalhost
// ============================================================================
#[test]
fn subgraph_and_service_call_refinements_reject_non_callable_and_purge_localhost() {
    let ws = TempWorkspace::new("refinements");
    ws.write("ci-streaming-github-actions/deploy.sh", "#!/usr/bin/env bash\necho 'streaming action'\n");
    ws.write("ops-artifact-infra-mgmt/tf/modules/roles/main.tf", "variable \"role_name\" { type = string }\n");
    ws.write(
        "shared-commons-data/build.gradle.kts",
        "plugins { `java-library` }\ngroup = \"com.acme.commons\"\nversion = \"1.0.0\"\n",
    );
    ws.write(
        "shared-commons-data/src/main/java/com/acme/commons/DataDto.java",
        "package com.acme.commons; public class DataDto {}\n",
    );

    ws.write(
        "ai-workflow-core-service/pyproject.toml",
        "[project]\nname = \"ai-workflow-core-service\"\nversion = \"0.1.0\"\ndependencies = [\"fastapi\"]\n",
    );
    ws.write(
        "ai-workflow-core-service/app/main.py",
        r#"
from fastapi import FastAPI
import requests

app = FastAPI()

@app.get("/skills/{skill_id}/configurations")
def get_skill_configs(skill_id: str, conn):
    conn.execute("SELECT column_name FROM information_schema.columns WHERE table_name = 'skills'")
    conn.execute("SELECT id FROM workflow_schema.skill_configs WHERE skill_id = '1'")
    requests.get("http://localhost:8080/health")
    return {"id": skill_id}
"#,
    );

    ws.write(
        "web-portal-app/package.json",
        r#"{"name": "@acme/web-portal-app", "version": "1.0.0", "dependencies": {"axios": "^1.7.0", "react": "^18.0.0"}}"#,
    );
    ws.write("web-portal-app/tsconfig.json", r#"{"compilerOptions":{"strict":true}}"#);
    ws.write(
        "web-portal-app/src/api.ts",
        r#"
import axios from 'axios';
export async function loadSkillConfig(skillId: string) {
    await axios.get('http://localhost:3000/ping');
    return axios.get(`https://ai-workflow-core-service/skills/${skillId}/configurations`);
}
"#,
    );

    let store = ws.scan();

    let non_callable = query_rows(
        &store,
        "MATCH (a)-[:SERVICE_CALL]->(b:Project) WHERE b.ecosystem IN ['terraform', 'shell', 'powershell'] OR b.name = 'shared-commons-data' RETURN a.name, b.name",
    );
    assert!(
        non_callable.is_empty(),
        "terraform/shell/0-endpoint libraries must never be SERVICE_CALL targets: {non_callable:?}"
    );

    let noisy_tables = query_rows(
        &store,
        "MATCH (t:Table) WHERE toLower(t.name) IN ['columns', 'tables', 'attrs', 'findloopblockersplugin'] RETURN t.name",
    );
    assert!(
        noisy_tables.is_empty(),
        "SQL catalog views / noise must not become Table nodes: {noisy_tables:?}"
    );

    let loopback_ext = query_rows(
        &store,
        "MATCH (es:ExternalService) WHERE toLower(es.name) IN ['localhost', '127.0.0.1', '0.0.0.0', '::1'] OR toLower(es.name) STARTS WITH 'localhost:' RETURN es.name",
    );
    assert!(
        loopback_ext.is_empty(),
        "loopback placeholders must be purged from persisted ExternalService nodes: {loopback_ext:?}"
    );
}

// ============================================================================
// 6. PartitionClusters_SeparatesSharedLibraries_GroupsFanOutIntegrations_AndProjectsLazyGraph
// ============================================================================
#[test]
fn partition_clusters_separates_shared_libraries_and_groups_fanout_integrations() {
    let ws = TempWorkspace::new("clusters_fanout");

    let write_ts = |folder: &str, pkg: &str, deps: &[&str], is_lib: bool| {
        let deps_json = deps
            .iter()
            .map(|d| format!("\"{d}\": \"^1.0.0\""))
            .collect::<Vec<_>>()
            .join(", ");
        let main_fields = if is_lib {
            "\"main\": \"dist/index.js\", \"types\": \"dist/index.d.ts\","
        } else {
            ""
        };
        ws.write(
            &format!("{folder}/package.json"),
            &format!(
                r#"{{
                  "name": "{pkg}",
                  "version": "1.0.0",
                  {main_fields}
                  "dependencies": {{ {deps_json} }}
                }}"#
            ),
        );
        ws.write(&format!("{folder}/tsconfig.json"), r#"{"compilerOptions":{"strict":true}}"#);
        ws.write(&format!("{folder}/src/index.ts"), &format!("export const svc = '{folder}';\n"));
    };

    write_ts("ats-shared-kernel", "@ats/shared-kernel", &[], true);
    write_ts("legacy-docs-archive", "@ats/legacy-docs-archive", &[], true);
    write_ts("ats-candidate-api", "@ats/candidate-api", &["@ats/candidate-domain", "@ats/shared-kernel"], false);
    write_ts("ats-candidate-domain", "@ats/candidate-domain", &["@ats/shared-kernel"], true);

    for i in 1..=28 {
        let suffix = if i <= 14 {
            format!("erp-{i:02}")
        } else {
            format!("crm-{i:02}")
        };
        write_ts(
            &format!("integration-service-{suffix}"),
            &format!("@ats/integration-service-{suffix}"),
            &["@ats/shared-kernel"],
            false,
        );
    }

    write_ts("billing-special-worker", "@ats/billing-special-worker", &[], false);
    ws.write(
        ".ce/clusters.json",
        r#"[{"name": "billing-custom", "displayName": "Billing Custom Cluster", "members": ["billing-special-worker"]}]"#,
    );

    let store = ws.scan();
    let svc = AnalysisService::new(&store);
    let manual_raw = std::fs::read_to_string(ws.root.join(".ce/clusters.json")).ok();
    let manual_val: Option<serde_json::Value> = manual_raw
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok());

    let report = svc
        .partition_workspace_clusters(None, 1.0, 0.15, manual_val.as_ref())
        .expect("partition_workspace_clusters");

    let shared = report
        .shared_libraries
        .as_ref()
        .expect("shared_libraries cluster must exist");
    assert!(shared.members.iter().any(|m| m == "ats-shared-kernel"));
    assert!(!shared.members.iter().any(|m| m == "legacy-docs-archive"));
    assert!(report.standalone_units.iter().any(|u| u == "legacy-docs-archive"));

    let integration_pool = report
        .clusters
        .iter()
        .find(|c| c.id == "integration-service")
        .expect("expected integration-service FanOutPool cluster");
    assert_eq!(integration_pool.unit_count, 28);

    let collapsed = ws.domain_view(Vec::new());
    let nodes = collapsed
        .get("nodes")
        .and_then(|v| v.as_array())
        .expect("nodes array");
    assert!(
        nodes.len() < 12,
        "28 integration leaves must be collapsed by default, got {} nodes",
        nodes.len()
    );
    assert!(
        nodes.iter().any(|n| {
            let id = str_cell(&n["id"]);
            id.starts_with("cluster:") && id != "cluster:shared-libraries"
        }),
        "expected a collapsed cluster:* node for the 28 fan-out integration leaves; got {:?}",
        nodes.iter().map(|n| str_cell(&n["id"])).collect::<Vec<_>>()
    );
}
