using CodeExplorer.Core.Mcp;
using NUnit.Framework;

namespace CodeExplorer.Tests;

[TestFixture]
public class PolyglotPythonCallersAndDepsRegressionTests
{
    private string _workspaceDir = string.Empty;

    [OneTimeSetUp]
    public async Task SetUpAsync()
    {
        var baseTmp = Path.Combine(Path.GetTempPath(), "ce_issue18_" + Guid.NewGuid().ToString("N"));
        _workspaceDir = Path.Combine(baseTmp, "PolicyGraph");
        Directory.CreateDirectory(Path.Combine(_workspaceDir, "cmd", "server"));
        Directory.CreateDirectory(Path.Combine(_workspaceDir, "scripts"));
        Directory.CreateDirectory(Path.Combine(_workspaceDir, "web", "src", "components"));
        Directory.CreateDirectory(Path.Combine(_workspaceDir, ".codeexplorer"));

        // 1. Polyglot root: both go.mod AND PEP 621 pyproject.toml in the same root directory
        await File.WriteAllTextAsync(Path.Combine(_workspaceDir, "go.mod"), """
            module github.com/acme/policy-graph

            go 1.23

            require github.com/jackc/pgx/v5 v5.6.0
            """);

        await File.WriteAllTextAsync(Path.Combine(_workspaceDir, "pyproject.toml"), """
            [project]
            name = "policy-graph"
            version = "0.2.0"
            requires-python = ">=3.11"
            dependencies = [
                "psycopg[binary]>=3.1",
                "httpx>=0.27",
                "google-genai>=1.0; python_version >= '3.11'",
            ]

            [project.optional-dependencies]
            dev = [
                "pytest>=8.0",
            ]
            """);

        await File.WriteAllTextAsync(Path.Combine(_workspaceDir, "cmd", "server", "main.go"), """
            package main

            func main() {
            }
            """);

        // 2. Separate TypeScript frontend with generic `load()` helper functions
        await File.WriteAllTextAsync(Path.Combine(_workspaceDir, "web", "package.json"), """
            {
              "name": "web",
              "dependencies": {
                "react": "^19.0.0"
              }
            }
            """);
        await File.WriteAllTextAsync(Path.Combine(_workspaceDir, "web", "tsconfig.json"), "{}");

        await File.WriteAllTextAsync(Path.Combine(_workspaceDir, "web", "src", "components", "SettingsView.tsx"), """
            export function SettingsView() {
              async function load() {
                return true;
              }
              void load();
              return null;
            }
            """);

        await File.WriteAllTextAsync(Path.Combine(_workspaceDir, "web", "src", "components", "StatisticsView.tsx"), """
            export function StatisticsView() {
              const load = () => 42;
              load();
              return null;
            }
            """);

        // 3. Python class with generic method names `load()` and `resolve()`
        await File.WriteAllTextAsync(Path.Combine(_workspaceDir, "scripts", "entity_normalizer.py"), """
            class EntityNormalizer:
                def load(self) -> None:
                    pass

                def resolve(self, raw_name: str) -> str:
                    return raw_name.strip().lower()
            """);

        // Unrelated Python scripts calling `Path(__file__).resolve()` and `json.load(...)` at top-level
        await File.WriteAllTextAsync(Path.Combine(_workspaceDir, "scripts", "build_canonical_seed.py"), """
            import json
            from pathlib import Path

            ROOT = Path(__file__).resolve().parents[1]
            with open(ROOT / "seed.json", "r", encoding="utf-8") as fh:
                DATA = json.load(fh)
            """);

        await File.WriteAllTextAsync(Path.Combine(_workspaceDir, "scripts", "fetch_confluence.py"), """
            from pathlib import Path

            SCRIPT_DIR = Path(__file__).resolve().parent
            """);

        // Genuine caller of EntityNormalizer
        await File.WriteAllTextAsync(Path.Combine(_workspaceDir, "scripts", "normalize_entities.py"), """
            from entity_normalizer import EntityNormalizer

            def run_normalization(raw: str) -> str:
                norm = EntityNormalizer()
                norm.load()
                return norm.resolve(raw)
            """);

        // 4. Sibling Python module imported and instantiated inside a function
        await File.WriteAllTextAsync(Path.Combine(_workspaceDir, "scripts", "graph_writer.py"), """
            def parse_as_of_utc(raw: str) -> str:
                return raw

            class BitemporalGraphWriter:
                def __init__(self, conn) -> None:
                    self.conn = conn

                def write_nodes(self, rows: list) -> int:
                    return len(rows)
            """);

        await File.WriteAllTextAsync(Path.Combine(_workspaceDir, "scripts", "ingest_building_blocks.py"), """
            def ingest_blocks(pcon) -> int:
                from graph_writer import BitemporalGraphWriter, parse_as_of_utc

                ts = parse_as_of_utc("2026-01-01T00:00:00Z")
                writer = BitemporalGraphWriter(pcon)
                return writer.write_nodes([ts])
            """);

        var dbPath = Path.Combine(_workspaceDir, ".codeexplorer", "graph.db");
        await using var client = new SqliteGraphClient(dbPath);
        WorkspaceIndexer.AutoRegisterParsers();
        var indexer = new WorkspaceIndexer(client);
        await indexer.IndexAsync(_workspaceDir, _workspaceDir, clear: true);
    }

    [OneTimeTearDown]
    public void TearDown()
    {
        var parent = Path.GetDirectoryName(_workspaceDir);
        if (!string.IsNullOrEmpty(parent) && Directory.Exists(parent))
        {
            try
            {
                Directory.Delete(parent, recursive: true);
            }
            catch
            {
                // Ignore transient file lock cleanup errors on Windows
            }
        }
    }

    [Test]
    public async Task GetCallers_EntityNormalizer_ExcludesUnscopedModuleInitAndCrossLanguageTypeScriptCalls()
    {
        var dbPath = Path.Combine(_workspaceDir, ".codeexplorer", "graph.db");
        await using var client = new SqliteGraphClient(dbPath);
        using var repo = new CodeExplorerRepository(client, defaultWorkspacePath: _workspaceDir);

        var callersYaml = await repo.GetCallersAsync("EntityNormalizer", includeTests: true, workspacePath: _workspaceDir);

        callersYaml.Should().Contain("run_normalization");
        callersYaml.Should().Contain("scripts/normalize_entities.py");

        callersYaml.Should().NotContain("build_canonical_seed.py");
        callersYaml.Should().NotContain("fetch_confluence.py");
        callersYaml.Should().NotContain("<module_init>");
        callersYaml.Should().NotContain("SettingsView");
        callersYaml.Should().NotContain("StatisticsView");
    }

    [Test]
    public async Task GetCallers_BitemporalGraphWriter_FindsFunctionScopedPythonImportAndInstantiation()
    {
        var dbPath = Path.Combine(_workspaceDir, ".codeexplorer", "graph.db");
        await using var client = new SqliteGraphClient(dbPath);
        using var repo = new CodeExplorerRepository(client, defaultWorkspacePath: _workspaceDir);

        var classCallers = await repo.GetCallersAsync("BitemporalGraphWriter", includeTests: true, workspacePath: _workspaceDir);
        classCallers.Should().Contain("ingest_blocks");
        classCallers.Should().Contain("scripts/ingest_building_blocks.py");

        var methodCallers = await repo.GetCallersAsync("BitemporalGraphWriter.write_nodes", includeTests: true, workspacePath: _workspaceDir);
        methodCallers.Should().Contain("ingest_blocks");

        var helperCallers = await repo.GetCallersAsync("parse_as_of_utc", includeTests: true, workspacePath: _workspaceDir);
        helperCallers.Should().Contain("ingest_blocks");
    }

    [Test]
    public async Task GetProjectDependencies_PolyglotRootPyProjectToml_FindsPolicyGraphAndPep621Packages()
    {
        var dbPath = Path.Combine(_workspaceDir, ".codeexplorer", "graph.db");
        await using var client = new SqliteGraphClient(dbPath);
        using var repo = new CodeExplorerRepository(client, defaultWorkspacePath: _workspaceDir);

        var depsYaml = await repo.GetProjectDependenciesAsync(projectFilter: "policy-graph", workspacePath: _workspaceDir);

        depsYaml.Should().NotBe("[]");
        depsYaml.Should().Contain("policy-graph");
        depsYaml.Should().Contain("psycopg[binary]");
        depsYaml.Should().Contain("httpx");
        depsYaml.Should().Contain("google-genai");
        depsYaml.Should().Contain("pytest");
    }
}
