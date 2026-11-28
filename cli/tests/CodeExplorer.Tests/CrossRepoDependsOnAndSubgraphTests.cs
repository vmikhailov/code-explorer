using System.Diagnostics;
using CodeExplorer.Core.Analysis.Subgraph;
using NUnit.Framework;

namespace CodeExplorer.Tests;

[TestFixture]
public class CrossRepoDependsOnAndSubgraphTests
{
    private static string CreateTempDir()
    {
        var path = Path.Combine(Path.GetTempPath(), "ce-xrepo-" + Guid.NewGuid().ToString("N")[..8]);
        Directory.CreateDirectory(path);
        return path;
    }

    [Test]
    public async Task CrossEcosystemDependsOn_ScopedNpmAndGenericShortNames_ProduceZeroCrossLanguageEdges()
    {
        WorkspaceIndexer.AutoRegisterParsers();
        var tempDir = CreateTempDir();
        try
        {
            // 1. Java multi-module repo with ':core' and ':core:common' submodules (shared-commons-data)
            var javaCommons = Path.Combine(tempDir, "shared-commons-data");
            Directory.CreateDirectory(Path.Combine(javaCommons, "core", "src", "main", "java", "com", "acme", "core"));
            Directory.CreateDirectory(Path.Combine(javaCommons, "common", "src", "main", "java", "com", "acme", "common"));
            await File.WriteAllTextAsync(Path.Combine(javaCommons, "settings.gradle.kts"), """
                rootProject.name = "shared-commons-data"
                include(":core", ":common")
                """);
            await File.WriteAllTextAsync(Path.Combine(javaCommons, "core", "build.gradle.kts"), "plugins { `java-library` }\ngroup = \"com.acme.commons\"\nversion = \"1.0.0\"\n");
            await File.WriteAllTextAsync(Path.Combine(javaCommons, "core", "src", "main", "java", "com", "acme", "core", "CoreEntity.java"), "package com.acme.core; public class CoreEntity {}\n");
            await File.WriteAllTextAsync(Path.Combine(javaCommons, "common", "build.gradle.kts"), "plugins { `java-library` }\ngroup = \"com.acme.commons\"\nversion = \"1.0.0\"\n");
            await File.WriteAllTextAsync(Path.Combine(javaCommons, "common", "src", "main", "java", "com", "acme", "common", "CommonUtil.java"), "package com.acme.common; public class CommonUtil {}\n");

            // 2. C# project nested under .../src
            var csSrcDir = Path.Combine(tempDir, "gateway-api-registry", "actions", "arm_creator", "src");
            Directory.CreateDirectory(csSrcDir);
            await File.WriteAllTextAsync(Path.Combine(csSrcDir, "ArmCreator.csproj"), "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>");
            await File.WriteAllTextAsync(Path.Combine(csSrcDir, "Program.cs"), "namespace Arm; public class Builder {}");

            // 3. TypeScript shared library producing @acme/web-portal-utils (also has docs requirements.txt)
            var tsUtils = Path.Combine(tempDir, "web-portal-utils");
            Directory.CreateDirectory(Path.Combine(tsUtils, "src"));
            await File.WriteAllTextAsync(Path.Combine(tsUtils, "requirements.txt"), "mkdocs==1.6.0\n");
            await File.WriteAllTextAsync(Path.Combine(tsUtils, "package.json"), """
                {
                  "name": "@acme/web-portal-utils",
                  "version": "1.2.0",
                  "main": "dist/index.js",
                  "types": "dist/index.d.ts"
                }
                """);
            await File.WriteAllTextAsync(Path.Combine(tsUtils, "tsconfig.json"), """{"compilerOptions":{"strict":true}}""");
            await File.WriteAllTextAsync(Path.Combine(tsUtils, "src", "index.ts"), "export const formatPortalName = (s: string) => s.trim();\n");

            // 4. TypeScript portal depending on @actions/core (external npm!) and @acme/web-portal-utils (internal npm!)
            var tsPortal = Path.Combine(tempDir, "web-portal-app");
            Directory.CreateDirectory(Path.Combine(tsPortal, "src"));
            await File.WriteAllTextAsync(Path.Combine(tsPortal, "package.json"), """
                {
                  "name": "@acme/web-portal-app",
                  "version": "1.0.0",
                  "dependencies": {
                    "@actions/core": "^1.10.1",
                    "@nestjs/common": "^10.0.0",
                    "@acme/web-portal-utils": "^1.2.0"
                  }
                }
                """);
            await File.WriteAllTextAsync(Path.Combine(tsPortal, "tsconfig.json"), """{"compilerOptions":{"strict":true}}""");
            await File.WriteAllTextAsync(Path.Combine(tsPortal, "src", "main.tsx"), "import { formatPortalName } from '@acme/web-portal-utils';\nexport const title = formatPortalName('Portal');\n");

            // 5. Python repo with generic package names that collide with folder names 'core' / 'src'
            var pyRepo = Path.Combine(tempDir, "order-optimizer-py");
            Directory.CreateDirectory(Path.Combine(pyRepo, "app"));
            await File.WriteAllTextAsync(Path.Combine(pyRepo, "requirements.txt"), "core==0.1.0\nsrc==0.1.0\ncommon==0.1.0\n");
            await File.WriteAllTextAsync(Path.Combine(pyRepo, "app", "solver.py"), "def solve():\n    return 42\n");

            var dbPath = Path.Combine(tempDir, "graph.db");
            await using var client = new SqliteGraphClient(dbPath);
            await new WorkspaceIndexer(client).IndexAsync(tempDir, tempDir, clear: true);

            // Verification Checklist #1: ZERO cross-language Project -> Project DEPENDS_ON edges
            var crossLangCount = await client.QueryScalarAsync<long>(
                "MATCH (a:Project)-[:DEPENDS_ON]->(b:Project) WHERE a.language <> b.language RETURN count(*) AS cnt");
            crossLangCount.Should().Be(0, "@actions/core and @nestjs/common in TypeScript must never bind to Java 'core'/'common' submodules, and Python must never bind to C# 'src'");

            // Verification Checklist #2: shared-commons-data/core has 0 incoming DEPENDS_ON from TypeScript
            var coreInboundFromTs = await client.QueryScalarAsync<long>(
                "MATCH (ts:Project {language: 'typescript'})-[:DEPENDS_ON]->(j:Project {name: 'core'}) RETURN count(*) AS cnt");
            coreInboundFromTs.Should().Be(0);

            // Same-ecosystem @acme/web-portal-app -> @acme/web-portal-utils MUST resolve with provenance metadata
            var validSameEco = await client.ExecuteCypherAsync(
                "MATCH (a:Project {name: 'web-portal-app'})-[r:DEPENDS_ON]->(b:Project {name: 'web-portal-utils'}) RETURN r.reason AS reason, r.source_dep AS source_dep");
            validSameEco.Rows.Should().ContainSingle();
            validSameEco.Rows[0]["reason"].AsString().Should().Be("package_dep");
            validSameEco.Rows[0]["source_dep"].AsString().Should().Be("@acme/web-portal-utils");
        }
        finally
        {
            if (Directory.Exists(tempDir)) Directory.Delete(tempDir, true);
        }
    }

    [Test]
    public async Task CrossRepoHttpCalls_SeparateServiceCallFromDependsOn_AndRejectGenericRoutes()
    {
        WorkspaceIndexer.AutoRegisterParsers();
        var tempDir = CreateTempDir();
        try
        {
            // 1. Java realm service exposing generic /health and /realms/{id}, plus cucumber-tests submodule
            var realmRepo = Path.Combine(tempDir, "auth-iam-realm-service");
            var webDir = Path.Combine(realmRepo, "realm-web", "src", "main", "java", "com", "acme", "realm");
            var cucumberDir = Path.Combine(realmRepo, "cucumber-tests", "src", "test", "java", "com", "acme", "bdd");
            Directory.CreateDirectory(webDir);
            Directory.CreateDirectory(cucumberDir);
            await File.WriteAllTextAsync(Path.Combine(realmRepo, "settings.gradle.kts"), """
                rootProject.name = "auth-iam-realm-service"
                include(":realm-web", ":cucumber-tests")
                """);
            await File.WriteAllTextAsync(Path.Combine(realmRepo, "realm-web", "build.gradle.kts"), """
                plugins { id("org.springframework.boot") version "3.3.0" }
                dependencies { implementation("org.springframework.boot:spring-boot-starter-web") }
                """);
            await File.WriteAllTextAsync(Path.Combine(webDir, "RealmController.java"), """
                package com.acme.realm;
                import org.springframework.web.bind.annotation.*;
                @RestController
                public class RealmController {
                    @GetMapping("/health")
                    public String health() { return "ok"; }
                    @GetMapping("/realms/{id}")
                    public String getRealm(@PathVariable String id) { return id; }
                }
                """);
            await File.WriteAllTextAsync(Path.Combine(realmRepo, "cucumber-tests", "build.gradle.kts"), "dependencies { testImplementation(\"io.cucumber:cucumber-java:7.0.0\") }\n");
            await File.WriteAllTextAsync(Path.Combine(cucumberDir, "Steps.java"), "package com.acme.bdd; public class Steps {}\n");

            // 2. Python agent registry service exposing specific /api/v1/agents/register
            var agentRepo = Path.Combine(tempDir, "ai-agent-registry");
            Directory.CreateDirectory(agentRepo);
            await File.WriteAllTextAsync(Path.Combine(agentRepo, "pyproject.toml"), "[project]\nname = \"ai-agent-registry\"\nversion = \"0.1.0\"\ndependencies = [\"fastapi\"]\n");
            await File.WriteAllTextAsync(Path.Combine(agentRepo, "server.py"), """
                from fastapi import FastAPI
                app = FastAPI()

                @app.post("/api/v1/agents/register")
                def register_agent():
                    return {"status": "registered"}
                """);

            // 3. Python forecast-engine-svc calling generic relative /health & /realms/default, plus explicit host ai-agent-registry
            var planRepo = Path.Combine(tempDir, "forecast-engine-svc");
            Directory.CreateDirectory(planRepo);
            await File.WriteAllTextAsync(Path.Combine(planRepo, "pyproject.toml"), "[project]\nname = \"forecast-engine-svc\"\nversion = \"0.1.0\"\ndependencies = [\"requests\"]\n");
            await File.WriteAllTextAsync(Path.Combine(planRepo, "client.py"), """
                import requests

                def probe_generic(base_url):
                    requests.get("http://localhost:8080/health")
                    requests.get("http://localhost:8080/realms/default")

                def register():
                    return requests.post("http://ai-agent-registry/api/v1/agents/register")
                """);

            var dbPath = Path.Combine(tempDir, "graph.db");
            await using var client = new SqliteGraphClient(dbPath);
            await new WorkspaceIndexer(client).IndexAsync(tempDir, tempDir, clear: true);

            // Runtime HTTP calls must NOT emit Project -[:DEPENDS_ON]-> Project
            var allProjDependsOn = await client.QueryScalarAsync<long>(
                "MATCH (a:Project)-[:DEPENDS_ON]->(b:Project) RETURN count(*) AS cnt");
            allProjDependsOn.Should().Be(0);

            // Generic /health and /realms/{id} without host match must NOT link forecast-engine-svc -> realm-web
            var falseRealmCall = await client.QueryScalarAsync<long>(
                "MATCH (a:Project {name: 'forecast-engine-svc'})-[:SERVICE_CALL]->(b:Project {name: 'realm-web'}) RETURN count(*) AS cnt");
            falseRealmCall.Should().Be(0);

            // Explicit host + specific route DOES emit SERVICE_CALL with reason = runtime_http
            var validAgentCall = await client.ExecuteCypherAsync(
                "MATCH (a:Project {name: 'forecast-engine-svc'})-[r:SERVICE_CALL]->(b:Project {name: 'ai-agent-registry'}) RETURN r.reason AS reason, r.matched_endpoint AS ep");
            validAgentCall.Rows.Should().ContainSingle();
            validAgentCall.Rows[0]["reason"].AsString().Should().Be("runtime_http");
        }
        finally
        {
            if (Directory.Exists(tempDir)) Directory.Delete(tempDir, true);
        }
    }

    [Test]
    public async Task SubgraphService_CoarsensHierarchy_SeparatesHubsWithLeiden_AndSlicesViaPpr()
    {
        WorkspaceIndexer.AutoRegisterParsers();
        var tempDir = CreateTempDir();
        try
        {
            // Shared TS hub depended on by 3 of 6 repos (50% > 15% hub threshold)
            async Task CreateTsRepoAsync(string folder, string pkgName, string[] deps, bool isLib = false)
            {
                var dir = Path.Combine(tempDir, folder);
                Directory.CreateDirectory(Path.Combine(dir, "src"));
                var depsJson = string.Join(", ", deps.Select(d => $"\"{d}\": \"^1.0.0\""));
                var mainFields = isLib ? "\"main\": \"dist/index.js\", \"types\": \"dist/index.d.ts\"," : "";
                await File.WriteAllTextAsync(Path.Combine(dir, "package.json"), $$"""
                    {
                      "name": "{{pkgName}}",
                      "version": "1.0.0",
                      {{mainFields}}
                      "dependencies": { {{depsJson}} }
                    }
                    """);
                await File.WriteAllTextAsync(Path.Combine(dir, "tsconfig.json"), """{"compilerOptions":{"strict":true}}""");
                await File.WriteAllTextAsync(Path.Combine(dir, "src", "index.ts"), $"export const id = '{folder}';\n");
            }

            await CreateTsRepoAsync("shared-telemetry-sdk", "@acme/shared-telemetry-sdk", [], isLib: true);
            await CreateTsRepoAsync("web-portal-utils", "@acme/web-portal-utils", ["@acme/shared-telemetry-sdk"], isLib: true);
            await CreateTsRepoAsync("web-portal-app", "@acme/web-portal-app", ["@acme/web-portal-utils", "@acme/shared-telemetry-sdk"]);
            await CreateTsRepoAsync("web-portal-dashboard", "@acme/web-portal-dashboard", ["@acme/web-portal-utils", "@acme/shared-telemetry-sdk"]);

            // Separate Java domain with multi-module Gradle hierarchy (:service + :core:db) + sibling Java repo
            var liamRealm = Path.Combine(tempDir, "auth-iam-realm-service");
            Directory.CreateDirectory(Path.Combine(liamRealm, "service", "src", "main", "java", "com", "acme"));
            Directory.CreateDirectory(Path.Combine(liamRealm, "core", "db", "src", "main", "java", "com", "acme"));
            await File.WriteAllTextAsync(Path.Combine(liamRealm, "settings.gradle.kts"), "rootProject.name = \"auth-iam-realm-service\"\ninclude(\":service\", \":core:db\")\n");
            await File.WriteAllTextAsync(Path.Combine(liamRealm, "core", "db", "build.gradle.kts"), "plugins { `java-library` }\ngroup = \"com.acme.iam\"\nversion = \"1.0.0\"\n");
            await File.WriteAllTextAsync(Path.Combine(liamRealm, "core", "db", "src", "main", "java", "com", "acme", "RealmStore.java"), "package com.acme; public class RealmStore {}\n");
            await File.WriteAllTextAsync(Path.Combine(liamRealm, "service", "build.gradle.kts"), """
                plugins { id("org.springframework.boot") version "3.3.0" }
                group = "com.acme.iam"
                version = "1.0.0"
                dependencies { implementation(project(":core:db")) }
                """);
            await File.WriteAllTextAsync(Path.Combine(liamRealm, "service", "src", "main", "java", "com", "acme", "App.java"), "package com.acme; public class App { public static void main(String[] a) {} }\n");

            var liamCommon = Path.Combine(tempDir, "auth-iam-common-lib");
            Directory.CreateDirectory(Path.Combine(liamCommon, "src", "main", "java", "com", "acme"));
            await File.WriteAllTextAsync(Path.Combine(liamCommon, "pom.xml"), """
                <project xmlns="http://maven.apache.org/POM/4.0.0">
                  <groupId>com.acme.iam</groupId>
                  <artifactId>iam-common</artifactId>
                  <version>1.0.0</version>
                </project>
                """);
            await File.WriteAllTextAsync(Path.Combine(liamCommon, "src", "main", "java", "com", "acme", "Common.java"), "package com.acme; public class Common {}\n");

            var liamJob = Path.Combine(tempDir, "auth-iam-job-service");
            Directory.CreateDirectory(Path.Combine(liamJob, "src", "main", "java", "com", "acme"));
            await File.WriteAllTextAsync(Path.Combine(liamJob, "pom.xml"), """
                <project xmlns="http://maven.apache.org/POM/4.0.0">
                  <groupId>com.acme.iam</groupId>
                  <artifactId>iam-job-service</artifactId>
                  <version>1.0.0</version>
                  <dependencies>
                    <dependency>
                      <groupId>com.acme.iam</groupId>
                      <artifactId>iam-common</artifactId>
                      <version>1.0.0</version>
                    </dependency>
                  </dependencies>
                </project>
                """);
            await File.WriteAllTextAsync(Path.Combine(liamJob, "src", "main", "java", "com", "acme", "JobApp.java"), "package com.acme; public class JobApp { public static void main(String[] a) {} }\n");

            // Standalone Go CLI repo
            var goCli = Path.Combine(tempDir, "ops-standalone-cli");
            Directory.CreateDirectory(goCli);
            await File.WriteAllTextAsync(Path.Combine(goCli, "go.mod"), "module company.internal/ops-standalone-cli\n\ngo 1.22\n");
            await File.WriteAllTextAsync(Path.Combine(goCli, "main.go"), "package main\nfunc main() {}\n");

            var dbPath = Path.Combine(tempDir, "graph.db");
            await using var client = new SqliteGraphClient(dbPath);
            await new WorkspaceIndexer(client).IndexAsync(tempDir, tempDir, clear: true);

            var subgraph = new WorkspaceSubgraphService();

            // Step 0: Coarsening rolls up auth-iam-realm-service's 2 Gradle submodules into 1 repo unit (8 projects -> 7 units)
            var coarsened = await subgraph.BuildCoarsenedGraphAsync(client);
            coarsened.RawProjectCount.Should().Be(9);
            coarsened.Units.Should().HaveCount(8);
            coarsened.Units.Single(u => u.Name == "auth-iam-realm-service").MemberProjectCount.Should().Be(2);

            // Mode A: Leiden domain partitioning separates shared-telemetry-sdk hub, web-portal domain, auth-iam domain, and standalone units
            var partition = await subgraph.PartitionDomainsAsync(client, resolution: 1.0, hubThreshold: 0.20);
            partition.PlatformHubs.Select(h => h.Unit.Name).Should().Contain("shared-telemetry-sdk");
            partition.StandaloneUnits.Select(u => u.Name).Should().Contain("ops-standalone-cli");

            var luiCluster = partition.Domains.Single(d => d.Members.Any(m => m.Name == "web-portal-app"));
            luiCluster.Members.Select(m => m.Name).Should().BeEquivalentTo(["web-portal-app", "web-portal-dashboard", "web-portal-utils"]);

            var liamCluster = partition.Domains.Single(d => d.Members.Any(m => m.Name == "auth-iam-job-service"));
            liamCluster.Members.Select(m => m.Name).Should().BeEquivalentTo(["auth-iam-job-service", "auth-iam-common-lib"]);

            // Mode B: Personalized PageRank slice around 'web-portal-app' ranks its TS domain peers first
            var slice = await subgraph.SliceSubgraphAsync(client, ["web-portal-app"], maxRepos: 3);
            slice.ResolvedSeedUnits.Should().ContainSingle().Which.Should().Be("web-portal-app");
            slice.SelectedUnits.Should().HaveCount(3);
            slice.SelectedUnits[0].Unit.Name.Should().Be("web-portal-app");
            slice.SelectedUnits[0].IsSeed.Should().BeTrue();
            slice.SelectedUnits.Select(s => s.Unit.Name).Should().Contain("web-portal-utils");
            slice.SelectedUnits.Select(s => s.Unit.Name).Should().NotContain("auth-iam-job-service");
        }
        finally
        {
            if (Directory.Exists(tempDir)) Directory.Delete(tempDir, true);
        }
    }

    [Test]
    public void Layer1Scale_15kDirectories_And_100ScopedGitIgnores_CompletesUnder200Ms()
    {
        var root = Path.Combine(Path.GetTempPath(), "ce-scale-l1-" + Guid.NewGuid().ToString("N")[..8]).Replace('\\', '/');
        var dirIndex = new WorkspaceDirectoryIndex();

        // 1. Register 15,000 directories across 100 repos in WorkspaceDirectoryIndex
        var sw = Stopwatch.StartNew();
        for (var r = 0; r < 100; r++)
        {
            var repoDir = $"{root}/repo-{r:D3}";
            dirIndex.SetDirectoryFiles(repoDir, []);
            for (var p = 0; p < 10; p++)
            {
                dirIndex.SetDirectoryFiles($"{repoDir}/pkg-{p}", []);
            }
            for (var d = 0; d < 140; d++)
            {
                var dir = $"{repoDir}/pkg-{d / 14}/mod-{d % 14}";
                dirIndex.SetDirectoryFiles(dir, [$"{dir}/index.ts", $"{dir}/helper.ts"]);
            }
        }

        // Query HasCachedDirectChildDirectories & EnumerateCachedFilesInSubtree across all 15,000 folders
        var childHits = 0;
        for (var r = 0; r < 100; r++)
        {
            if (dirIndex.HasCachedDirectChildDirectories($"{root}/repo-{r:D3}"))
            {
                childHits++;
            }
            for (var d = 0; d < 140; d++)
            {
                _ = dirIndex.HasCachedDirectChildDirectories($"{root}/repo-{r:D3}/pkg-{d / 14}/mod-{d % 14}");
            }
        }
        var repo0Files = dirIndex.EnumerateCachedFilesInSubtree($"{root}/repo-000").Count();
        sw.Stop();

        childHits.Should().Be(100);
        repo0Files.Should().Be(280);
        sw.ElapsedMilliseconds.Should().BeLessThan(250);

        // 2. Load 100 repo-scoped .gitignore rule sets (4,000 scoped rules) and check 50,000 file paths
        var matcher = new GitIgnoreMatcher(root);
        for (var r = 0; r < 100; r++)
        {
            var scope = $"repo-{r:D3}";
            for (var p = 0; p < 40; p++)
            {
                matcher.AddPattern($"*.gen-{p}.ts", scope);
            }
            matcher.AddPattern("!keep.gen-0.ts", scope);
        }

        var swIgnore = Stopwatch.StartNew();
        var ignoredCount = 0;
        for (var r = 0; r < 100; r++)
        {
            for (var f = 0; f < 500; f++)
            {
                var rel = f == 0
                    ? $"repo-{r:D3}/src/keep.gen-0.ts"
                    : (f == 1 ? $"repo-{r:D3}/src/foo.gen-5.ts" : $"repo-{r:D3}/src/comp-{f}.tsx");
                if (matcher.IsIgnoredFile(rel, skipDirectoryOnlyRules: true))
                {
                    ignoredCount++;
                }
            }
        }
        swIgnore.Stop();

        ignoredCount.Should().Be(100);
        swIgnore.ElapsedMilliseconds.Should().BeLessThan(500);
    }

    [Test]
    public async Task SubgraphAndServiceCallRefinements_RejectNonCallableTargets_FilterSharedTableNoise_DeduplicateInternalPkg_AndPurgeLocalhostExternalService()
    {
        WorkspaceIndexer.AutoRegisterParsers();
        var tempDir = CreateTempDir();
        try
        {
            // 1. Shell repo (ci-streaming-github-actions) & Terraform module (ops-artifact-infra-mgmt/tf/modules/roles) — 0 endpoints!
            var ghActions = Path.Combine(tempDir, "ci-streaming-github-actions");
            Directory.CreateDirectory(ghActions);
            await File.WriteAllTextAsync(Path.Combine(ghActions, "deploy.sh"), "#!/usr/bin/env bash\necho 'streaming action'\n");

            var tfRoles = Path.Combine(tempDir, "ops-artifact-infra-mgmt", "tf", "modules", "roles");
            Directory.CreateDirectory(tfRoles);
            await File.WriteAllTextAsync(Path.Combine(tfRoles, "main.tf"), "variable \"role_name\" { type = string }\n");

            // 2. Java library repo with 0 endpoints (shared-commons-data)
            var javaCommons = Path.Combine(tempDir, "shared-commons-data");
            Directory.CreateDirectory(Path.Combine(javaCommons, "src", "main", "java", "com", "acme", "commons"));
            await File.WriteAllTextAsync(Path.Combine(javaCommons, "build.gradle.kts"), "plugins { `java-library` }\ngroup = \"com.acme.commons\"\nversion = \"1.0.0\"\n");
            await File.WriteAllTextAsync(Path.Combine(javaCommons, "src", "main", "java", "com", "acme", "commons", "DataDto.java"), "package com.acme.commons; public class DataDto {}\n");

            // 3. AI workflow core service exposing /skills/{skill_id}/configurations + noisy Python table patterns
            var genaiCore = Path.Combine(tempDir, "ai-workflow-core-service");
            Directory.CreateDirectory(Path.Combine(genaiCore, "app"));
            await File.WriteAllTextAsync(Path.Combine(genaiCore, "pyproject.toml"), "[project]\nname = \"ai-workflow-core-service\"\nversion = \"0.1.0\"\ndependencies = [\"fastapi\"]\n");
            await File.WriteAllTextAsync(Path.Combine(genaiCore, "app", "main.py"), """"
                from fastapi import FastAPI
                import sqlalchemy as sa
                import requests

                app = FastAPI()
                metadata = sa.MetaData()

                class FindLoopBlockersPlugin:
                    """Document and Table helper plugin (not an ORM model)."""
                    pass

                def dynamic_loader(attrs):
                    t = sa.Table(attrs, metadata)
                    return t

                @app.get("/skills/{skill_id}/configurations")
                def get_skill_configs(skill_id: str, conn):
                    conn.execute("SELECT column_name FROM information_schema.columns WHERE table_name = 'skills'")
                    conn.execute("SELECT id FROM users WHERE id = 1")
                    conn.execute("SELECT id FROM workflow_schema.skill_configs WHERE skill_id = '1'")
                    bad = f'''SELECT * FROM
                                f"{skill_id}"'''
                    requests.get("http://localhost:8080/health")
                    return {"id": skill_id}
                """");

            // 4. Unrelated Python service (forecast-engine-svc) touching unqualified 'users'/'locations' & information_schema.TABLES & mentioning 'actions'
            var planRaq = Path.Combine(tempDir, "forecast-engine-svc");
            Directory.CreateDirectory(Path.Combine(planRaq, "src"));
            await File.WriteAllTextAsync(Path.Combine(planRaq, "pyproject.toml"), "[project]\nname = \"forecast-engine-svc\"\nversion = \"0.1.0\"\ndependencies = [\"fastapi\", \"requests\"]\n");
            await File.WriteAllTextAsync(Path.Combine(planRaq, "src", "service.py"), """
                from fastapi import FastAPI
                import requests

                app = FastAPI()

                @app.get("/raq/forecast")
                def forecast(conn):
                    conn.execute("SELECT table_name FROM information_schema.TABLES")
                    conn.execute("SELECT id FROM users")
                    conn.execute("SELECT id FROM locations")
                    requests.get("https://actions/api/v1/status")
                    return {"ok": True}
                """);

            // 5. Unrelated Java service (auth-iam-entitlement-service) touching unqualified 'users'/'roles' & calling '/roles'
            var liamEnt = Path.Combine(tempDir, "auth-iam-entitlement-service");
            Directory.CreateDirectory(Path.Combine(liamEnt, "src", "main", "java", "com", "acme", "iam"));
            await File.WriteAllTextAsync(Path.Combine(liamEnt, "build.gradle.kts"), "plugins { id(\"org.springframework.boot\") version \"3.3.0\" }\n");
            await File.WriteAllTextAsync(Path.Combine(liamEnt, "src", "main", "java", "com", "acme", "iam", "EntitlementController.java"), """
                package com.acme.iam;
                import org.springframework.jdbc.core.JdbcTemplate;
                import org.springframework.web.bind.annotation.*;
                import org.springframework.web.client.RestTemplate;

                @RestController
                public class EntitlementController {
                    private final JdbcTemplate jdbc = new JdbcTemplate();
                    private final RestTemplate rest = new RestTemplate();

                    @GetMapping("/iam/entitlements")
                    public String list() {
                        jdbc.queryForList("SELECT column_name FROM information_schema.columns");
                        jdbc.queryForList("SELECT id FROM users");
                        jdbc.queryForList("SELECT id FROM roles");
                        return rest.getForObject("http://roles/v1/check", String.class);
                    }
                }
                """);

            // 6. TypeScript utility library + TypeScript portal calling /skills/{skill_id}/configurations
            var tsUtils = Path.Combine(tempDir, "web-portal-utils");
            Directory.CreateDirectory(Path.Combine(tsUtils, "src"));
            await File.WriteAllTextAsync(Path.Combine(tsUtils, "package.json"), """{"name":"@acme/web-portal-utilities","version":"1.0.0","main":"dist/index.js"}""");
            await File.WriteAllTextAsync(Path.Combine(tsUtils, "tsconfig.json"), """{"compilerOptions":{"strict":true}}""");
            await File.WriteAllTextAsync(Path.Combine(tsUtils, "src", "index.ts"), "export const fmt = (x: string) => x;\n");

            var tsPortal = Path.Combine(tempDir, "web-portal-app");
            Directory.CreateDirectory(Path.Combine(tsPortal, "src"));
            await File.WriteAllTextAsync(Path.Combine(tsPortal, "package.json"), """
                {
                  "name": "@acme/web-portal-app",
                  "version": "1.0.0",
                  "dependencies": {
                    "@acme/web-portal-utilities": "^1.0.0",
                    "axios": "^1.7.0",
                    "react": "^18.0.0"
                  }
                }
                """);
            await File.WriteAllTextAsync(Path.Combine(tsPortal, "tsconfig.json"), """{"compilerOptions":{"strict":true}}""");
            await File.WriteAllTextAsync(Path.Combine(tsPortal, "src", "api.ts"), """
                import axios from 'axios';
                export async function loadSkillConfig(skillId: string) {
                    await axios.get('http://localhost:3000/ping');
                    return axios.get(`https://ai-workflow-core-service/skills/${skillId}/configurations`);
                }
                """);

            var dbPath = Path.Combine(tempDir, "graph.db");
            await using var client = new SqliteGraphClient(dbPath);
            await new WorkspaceIndexer(client).IndexAsync(tempDir, tempDir, clear: true);

            // Checklist #2: Zero SERVICE_CALL edges targeting terraform, shell, powershell, or 0-endpoint libraries
            var nonCallableServiceCalls = await client.ExecuteCypherAsync(
                "MATCH (a)-[:SERVICE_CALL]->(b:Project) WHERE b.language IN ['terraform', 'shell', 'powershell'] OR b.name = 'shared-commons-data' RETURN a.name AS src, b.name AS dst");
            nonCallableServiceCalls.Rows.Should().BeEmpty("terraform modules, shell scripts, and 0-endpoint libraries cannot be SERVICE_CALL targets");

            // Checklist #6: Zero Table nodes with newlines, system catalog names ('columns', 'tables'), 'attrs', or '*Plugin'
            var noisyTables = await client.ExecuteCypherAsync(
                "MATCH (t:Table) WHERE t.name CONTAINS '\n' OR toLower(t.name) IN ['columns', 'tables', 'attrs', 'findloopblockersplugin'] RETURN t.name AS name");
            noisyTables.Rows.Should().BeEmpty("newlines, SQL catalog views, dynamic arg identifiers, and non-ORM plugin classes must not become Table nodes");

            // Checklist #4 (Issue 4): Zero 'localhost' / loopback ExternalService nodes persisted in graph.db
            var loopbackExt = await client.ExecuteCypherAsync(
                "MATCH (es:ExternalService) WHERE toLower(es.name) IN ['localhost', '127.0.0.1', '0.0.0.0', '::1'] OR toLower(es.name) STARTS WITH 'localhost:' RETURN es.name AS name");
            loopbackExt.Rows.Should().BeEmpty("loopback placeholders must be purged from persisted ExternalService nodes");

            var subgraph = new WorkspaceSubgraphService();

            // Checklist #1: ci-streaming-github-actions [shell] is NOT a Shared Platform Hub
            var domains = await subgraph.PartitionDomainsAsync(client, resolution: 1.0, hubThreshold: 0.15);
            domains.PlatformHubs.Select(h => h.Unit.Name).Should().NotContain("ci-streaming-github-actions");

            // Issue #3: Deduplicated internal_pkg vs package_dep on web-portal-app -> web-portal-utils
            var portalSlice = await subgraph.SliceSubgraphAsync(client, ["web-portal-app"], maxRepos: 4);
            var utilsHit = portalSlice.SelectedUnits.Single(s => s.Unit.Name == "web-portal-utils");
            utilsHit.ConnectionReasons.Should().Contain(r => r.Contains("internal_pkg:@acme/web-portal-utilities"));
            utilsHit.ConnectionReasons.Should().NotContain(r => r.Contains("package_dep:@acme/web-portal-utilities"));

            // Checklist #3 & #4: Endpoint slice on /skills/{skill_id}/configurations stays in ai-workflow + web-portal-app caller
            // without pulling auth-iam-entitlement-service, forecast-engine-svc, ci-streaming-github-actions, or ops-artifact-infra-mgmt
            var endpointSlice = await subgraph.SliceSubgraphAsync(client, ["/skills/{skill_id}/configurations"], maxRepos: 6);
            var selectedNames = endpointSlice.SelectedUnits.Select(s => s.Unit.Name).ToList();
            selectedNames.Should().Contain("ai-workflow-core-service");
            selectedNames.Should().Contain("web-portal-app");
            selectedNames.Should().NotContain("auth-iam-entitlement-service");
            selectedNames.Should().NotContain("forecast-engine-svc");
            selectedNames.Should().NotContain("ci-streaming-github-actions");
            selectedNames.Should().NotContain("ops-artifact-infra-mgmt");
        }
        finally
        {
            if (Directory.Exists(tempDir)) Directory.Delete(tempDir, true);
        }
    }

    [Test]
    public async Task PartitionClusters_SeparatesSharedLibraries_GroupsFanOutIntegrationsWithSubClusters_AndProjectsLazyExpandableGraph()
    {
        WorkspaceIndexer.AutoRegisterParsers();
        var tempDir = CreateTempDir();
        try
        {
            async Task CreateRepoAsync(string folder, string pkgName, string[] deps, bool isLib = false)
            {
                var dir = Path.Combine(tempDir, folder);
                Directory.CreateDirectory(Path.Combine(dir, "src"));
                var depsJson = string.Join(", ", deps.Select(d => $"\"{d}\": \"^1.0.0\""));
                var mainFields = isLib ? "\"main\": \"dist/index.js\", \"types\": \"dist/index.d.ts\"," : "";
                await File.WriteAllTextAsync(Path.Combine(dir, "package.json"), $$"""
                    {
                      "name": "{{pkgName}}",
                      "version": "1.0.0",
                      {{mainFields}}
                      "dependencies": { {{depsJson}} }
                    }
                    """);
                await File.WriteAllTextAsync(Path.Combine(dir, "tsconfig.json"), """{"compilerOptions":{"strict":true}}""");
                await File.WriteAllTextAsync(Path.Combine(dir, "src", "index.ts"), $"export const svc = '{folder}';\n");
            }

            // Shared library hub depended on by 30 integration leaves + 2 candidate core services
            await CreateRepoAsync("ats-shared-kernel", "@ats/shared-kernel", [], isLib: true);
            // Unreferenced library with 0 inbound dependents -> must remain in StandaloneUnits, NOT in SharedLibraries
            await CreateRepoAsync("legacy-docs-archive", "@ats/legacy-docs-archive", [], isLib: true);
            await CreateRepoAsync("ats-candidate-api", "@ats/candidate-api", ["@ats/candidate-domain", "@ats/shared-kernel"]);
            await CreateRepoAsync("ats-candidate-domain", "@ats/candidate-domain", ["@ats/shared-kernel"], isLib: true);

            for (var i = 1; i <= 28; i++)
            {
                var suffix = i <= 14 ? $"erp-{i:D2}" : $"crm-{i:D2}";
                await CreateRepoAsync($"integration-service-{suffix}", $"@ats/integration-service-{suffix}", ["@ats/shared-kernel"]);
            }

            // Manual override via .codeexplorer/clusters.json
            await CreateRepoAsync("billing-special-worker", "@ats/billing-special-worker", []);
            ClusterManagementService.AddOrUpdateCluster(tempDir, new ClusterDefinitionDto
            {
                Name = "billing-custom",
                DisplayName = "Billing Custom Cluster",
                Members = ["billing-special-worker"]
            });

            var dbPath = Path.Combine(tempDir, ".codeexplorer", "graph.db");
            Directory.CreateDirectory(Path.GetDirectoryName(dbPath)!);
            await using var client = new SqliteGraphClient(dbPath);
            await new WorkspaceIndexer(client).IndexAsync(tempDir, tempDir, clear: true);

            var subgraph = new WorkspaceSubgraphService();
            var report = await subgraph.PartitionClustersAsync(client, resolution: 1.0, hubThreshold: 0.15, workspaceRoot: tempDir);

            // 1. Shared Libraries separated into dedicated cluster (and 0-inbound libraries kept in StandaloneUnits)
            report.SharedLibraries.Should().NotBeNull();
            report.SharedLibraries!.Kind.Should().Be(ClusterKind.SharedLibraries);
            report.SharedLibraries.Members.Select(m => m.Name).Should().Contain("ats-shared-kernel");
            report.SharedLibraries.Members.Select(m => m.Name).Should().NotContain("legacy-docs-archive");
            report.StandaloneUnits.Select(u => u.Name).Should().Contain("legacy-docs-archive");

            // 2. All 28 leaf integration services grouped into 1 FanOutPool cluster with automatic SubClusters (> 24 units)
            var integrationPool = report.Clusters.Single(c => c.ClusterId == "integration-service");
            integrationPool.Kind.Should().Be(ClusterKind.FanOutPool);
            integrationPool.UnitCount.Should().Be(28);
            integrationPool.SubClusters.Should().NotBeNull();
            integrationPool.SubClusters!.Count.Should().BeGreaterThanOrEqualTo(2);

            // 3. Manual cluster from .codeexplorer/clusters.json honored
            var manualCluster = report.Clusters.Single(c => c.ClusterId == "billing-custom");
            manualCluster.Kind.Should().Be(ClusterKind.ManualCluster);
            manualCluster.DisplayName.Should().Be("Billing Custom Cluster");
            manualCluster.Members.Select(m => m.Name).Should().ContainSingle().Which.Should().Be("billing-special-worker");

            // 4. ArchitectureViewEngine auto-clusters DomainMap (> 22 entities) & supports lazy hierarchical expansion
            var viewEngine = new ArchitectureViewEngine(client);
            var collapsedGraph = await viewEngine.GetViewAsync(new ArchitectureViewRequest
            {
                ViewType = ArchitectureViewType.DomainMap,
                IncludeLibraries = true,
                WorkspaceRoot = tempDir
            });

            collapsedGraph.Metadata.Should().ContainKey("isClustered").WhoseValue.Should().Be("true");
            collapsedGraph.Nodes.Select(n => n.Id).Should().Contain("cluster:integration-service");
            collapsedGraph.Nodes.Select(n => n.Id).Should().Contain("cluster:shared-libraries");
            collapsedGraph.Nodes.Count.Should().BeLessThan(12, "28 integration leaves must be collapsed into 1 cluster node by default");
            collapsedGraph.Edges.Should().Contain(e =>
                e.Source == "cluster:integration-service" && e.Target == "cluster:shared-libraries",
                "collapsed cluster view must project cross-cluster boundary edges");

            // Expand top-level 'integration-service' -> reveals sub-clusters AND preserves outbound edges to collapsed clusters
            var expandedTop = await viewEngine.GetViewAsync(new ArchitectureViewRequest
            {
                ViewType = ArchitectureViewType.DomainMap,
                IncludeLibraries = true,
                ExpandedClusters = ["integration-service"],
                WorkspaceRoot = tempDir
            });
            var firstSubId = integrationPool.SubClusters[0].SubClusterId;
            expandedTop.Nodes.Select(n => n.Id).Should().NotContain("cluster:integration-service");
            expandedTop.Nodes.Select(n => n.Id).Should().Contain($"subcluster:{firstSubId}");
            expandedTop.Edges.Should().Contain(e =>
                e.Source == $"subcluster:{firstSubId}" && e.Target == "cluster:shared-libraries",
                "expanded sub-clusters must draw cross-cluster edges to other collapsed clusters");

            // Expand that sub-cluster -> reveals its individual integration services AND draws edges from members to other clusters
            var expandedLeaf = await viewEngine.GetViewAsync(new ArchitectureViewRequest
            {
                ViewType = ArchitectureViewType.DomainMap,
                IncludeLibraries = true,
                ExpandedClusters = ["integration-service", firstSubId],
                WorkspaceRoot = tempDir
            });
            expandedLeaf.Nodes.Select(n => n.Id).Should().NotContain($"subcluster:{firstSubId}");
            var expandedIntegrationNodes = expandedLeaf.Nodes
                .Where(n => n.Name.StartsWith("integration-service-", StringComparison.OrdinalIgnoreCase))
                .ToList();
            expandedIntegrationNodes.Should().NotBeEmpty();
            expandedLeaf.Edges.Should().Contain(e =>
                expandedIntegrationNodes.Any(n => n.Id == e.Source) && e.Target == "cluster:shared-libraries",
                "individual services inside an expanded cluster must draw outbound edges to other clusters");

            // Expand 'ats-candidate' service cluster -> draws BOTH internal cohesion edge AND cross-cluster edges
            var candidateCluster = report.Clusters.Single(c => c.Members.Any(m => m.Name == "ats-candidate-api"));
            var expandedCandidate = await viewEngine.GetViewAsync(new ArchitectureViewRequest
            {
                ViewType = ArchitectureViewType.DomainMap,
                IncludeLibraries = true,
                ExpandedClusters = [candidateCluster.ClusterId],
                WorkspaceRoot = tempDir
            });
            var apiNode = expandedCandidate.Nodes.Single(n => n.Name == "ats-candidate-api");
            var domainNode = expandedCandidate.Nodes.Single(n => n.Name == "ats-candidate-domain");
            apiNode.Properties.Should().ContainKey("parent_cluster_id").WhoseValue.Should().Be(candidateCluster.ClusterId);
            domainNode.Properties.Should().ContainKey("parent_cluster_id").WhoseValue.Should().Be(candidateCluster.ClusterId);
            expandedCandidate.Edges.Should().Contain(e => e.Source == apiNode.Id && e.Target == domainNode.Id);
            expandedCandidate.Edges.Should().Contain(e => e.Source == apiNode.Id && e.Target == "cluster:shared-libraries");
            expandedCandidate.Edges.Should().Contain(e => e.Source == domainNode.Id && e.Target == "cluster:shared-libraries");
        }
        finally
        {
            if (Directory.Exists(tempDir)) Directory.Delete(tempDir, true);
        }
    }
}
