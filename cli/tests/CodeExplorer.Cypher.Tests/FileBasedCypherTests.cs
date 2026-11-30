using System.Text.RegularExpressions;
using CodeExplorer.Cypher.Compiler;
using CodeExplorer.Cypher.Parser;
using CodeExplorer.Cypher.Tests.Shared;
using Microsoft.Data.Sqlite;
using NUnit.Framework;

namespace CodeExplorer.Cypher.Tests;

[TestFixture]
public class FileBasedCypherTests
{
    private SqliteConnection _conn = null!;

    [OneTimeSetUp]
    public void SetUp()
    {
        _conn = new SqliteConnection("Data Source=:memory:");
        _conn.Open();
        SqliteCypherFunctions.Register(_conn);

        using var cmd = _conn.CreateCommand();

        cmd.CommandText = @"
            CREATE TABLE nodes (
                nid INTEGER PRIMARY KEY,
                id TEXT NOT NULL UNIQUE,
                kind INTEGER NOT NULL,
                name TEXT,
                path TEXT,
                file_path TEXT,
                properties JSONB NOT NULL
            );

            CREATE TABLE edges (
                from_id INTEGER NOT NULL,
                to_id INTEGER NOT NULL,
                kind INTEGER NOT NULL,
                properties JSONB NOT NULL
            );

            CREATE INDEX idx_edges_from ON edges(from_id);
            CREATE INDEX idx_edges_to ON edges(to_id);
            CREATE INDEX idx_edges_kind ON edges(kind);
            CREATE INDEX idx_nodes_kind ON nodes(kind);
        ";
        cmd.ExecuteNonQuery();
    }

    [OneTimeTearDown]
    public void TearDown()
    {
        _conn.Dispose();
    }

    [CypherFileSource("TestData/Queries")]
    public void Should_Parse_And_Compile_Cypher_Query(string filePath)
    {
        File.Exists(filePath).Should().BeTrue($"File does not exist: {filePath}");

        var queryText = File.ReadAllText(filePath);

        // 1. Parse into AST
        var ast = CypherQueryParser.Parse(queryText);
        ast.Should().NotBeNull("AST must not be null");
        ast.Matches.Should().NotBeEmpty("Query must have at least one MATCH clause");
        ast.Return.Should().NotBeNull("Query must have a RETURN clause");

        // 2. Compile to SQLite SQL
        var compiled = SqliteCompiler.Compile(ast);
        compiled.Sql.Should().NotBeNullOrEmpty("Compiled SQL must not be empty");

        // 3. Verify SQLite validity via EXPLAIN QUERY PLAN and direct execution

        using var cmd = _conn.CreateCommand();

        cmd.CommandText = $"EXPLAIN QUERY PLAN {compiled.Sql}";

        foreach (var (k, v) in compiled.Parameters)
        {
            var paramName = "@" + k.TrimStart('@');
            cmd.Parameters.AddWithValue(paramName, v ?? "dummy_val");
        }

        // Add dummy values for any query-level parameters like $symbolParam
        var matches = Regex.Matches(compiled.Sql, @"@[a-zA-Z0-9_]+");

        foreach (Match match in matches)
        {
            var pName = match.Value;

            if (!cmd.Parameters.Contains(pName))
            {
                object val = pName.Contains("skip", StringComparison.OrdinalIgnoreCase) ||
                             pName.Contains("limit", StringComparison.OrdinalIgnoreCase)
                    ? 10
                    : "dummy_val";
                cmd.Parameters.AddWithValue(pName, val);
            }
        }

        Assert.DoesNotThrow(() =>
        {
            using (cmd.ExecuteReader())
            {
            }
        }, "SQLite failed to explain/validate compiled SQL");

        // 4. Actually execute query against SQLite

        using var execCmd = _conn.CreateCommand();

        execCmd.CommandText = compiled.Sql;

        foreach (SqliteParameter p in cmd.Parameters)
        {
            execCmd.Parameters.AddWithValue(p.ParameterName, p.Value);
        }

        Assert.DoesNotThrow(() =>
        {
            using var execReader = execCmd.ExecuteReader();

            while (execReader.Read())
            {
                for (var i = 0; i < execReader.FieldCount; i++)
                {
                    var value = execReader.GetValue(i);
                }
            }
        }, "SQLite failed to execute compiled SQL");
    }
}
