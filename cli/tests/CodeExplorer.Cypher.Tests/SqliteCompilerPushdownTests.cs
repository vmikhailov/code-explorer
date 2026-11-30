using System.Text.Json;
using CodeExplorer.Cypher.Common;
using CodeExplorer.Cypher.Compiler;
using CodeExplorer.Cypher.Parser;
using CodeExplorer.Cypher.Tests.Shared;
using Microsoft.Data.Sqlite;
using NUnit.Framework;

namespace CodeExplorer.Cypher.Tests;

[TestFixture]
public class SqliteCompilerPushdownTests
{
    private SqliteConnection _conn = null!;

    [SetUp]
    public void SetUp()
    {
        _conn = new SqliteConnection("Data Source=:memory:");
        _conn.Open();
        SqliteCypherFunctions.Register(_conn);

        using var cmd = _conn.CreateCommand();
        cmd.CommandText = """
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

            CREATE INDEX idx_nodes_kind ON nodes(kind);
            CREATE UNIQUE INDEX idx_edges_from_kind_to ON edges(from_id, kind, to_id);
            CREATE INDEX idx_edges_to_kind_from ON edges(to_id, kind, from_id);
            CREATE INDEX idx_edges_kind_from_to ON edges(kind, from_id, to_id);
            """;
        cmd.ExecuteNonQuery();

        InsertNode("p:1", "Project", new() { ["name"] = "Orders" });
        InsertNode("s:1", "Service", new() { ["name"] = "OrdersApi" });
        InsertNode("f:1", "Function", new() { ["name"] = "SaveOrder", ["file_path"] = "orders/Save.cs" });
        InsertNode("t:1", "Table", new() { ["name"] = "ORDERS", ["schema"] = "billing" });
        InsertNode("tp:1", "Topic", new() { ["name"] = "order-created" });

        InsertEdge("s:1", "t:1", "WRITES_TO");
        InsertEdge("f:1", "t:1", "READS_FROM");
        InsertEdge("s:1", "tp:1", "PUBLISHES_TO");
    }

    [TearDown]
    public void TearDown() => _conn.Dispose();

    [Test]
    public void LabelsZero_InAndEquality_PushesDownIntegerKindIndexSeek()
    {
        var compiled = SqliteCompiler.Compile(CypherQueryParser.Parse(
            "MATCH (n) WHERE labels(n)[0] IN ['Project', 'Service'] OR labels(n)[0] = 'Topic' RETURN n.id AS id ORDER BY id"));

        compiled.Sql.Should().Contain("n.kind IN (");
        compiled.Sql.Should().Contain($"n.kind = {GraphKindCodec.EncodeNodeKind("Topic")}");
        ExplainPlan(compiled.Sql).Should().Contain("idx_nodes_kind");

        var rows = Execute(compiled.Sql, compiled.Parameters);
        rows.Select(r => (string)r["id"]!).Should().Equal(["p:1", "s:1", "tp:1"]);
    }

    [Test]
    public void CountAnonymousRelationships_ScansEdgesWithoutNodeJoins()
    {
        var compiled = SqliteCompiler.Compile(CypherQueryParser.Parse(
            "MATCH ()-[r]->() RETURN count(r) AS cnt"));

        compiled.Sql.Should().NotContain("JOIN nodes");
        var rows = Execute(compiled.Sql, compiled.Parameters);
        Convert.ToInt64(rows[0]["cnt"]).Should().Be(3L);
    }

    [Test]
    public void GroupByLabelsZero_AndCountNode_UsesCoveringKindIndex()
    {
        var compiled = SqliteCompiler.Compile(CypherQueryParser.Parse(
            "MATCH (n) RETURN labels(n)[0] AS k, count(n) AS c ORDER BY c DESC"));

        compiled.Sql.Should().Contain("GROUP BY n.kind");
        compiled.Sql.Should().Contain("COUNT(n.nid)");
        ExplainPlan(compiled.Sql).Should().Contain("COVERING INDEX idx_nodes_kind");

        var rows = Execute(compiled.Sql, compiled.Parameters);
        rows.Should().HaveCount(5);
    }

    [Test]
    public void UnconstrainedHeadToConstrainedTarget_AnchorsOnConstrainedTarget()
    {
        var compiled = SqliteCompiler.Compile(CypherQueryParser.Parse(
            "MATCH (n)-[r:READS_FROM|WRITES_TO]->(t:Table) RETURN n.id AS src, t.name AS tbl, type(r) AS rel ORDER BY src"));

        compiled.Sql.Should().StartWith("SELECT");
        compiled.Sql.Should().Contain("FROM nodes t");

        var rows = Execute(compiled.Sql, compiled.Parameters);
        rows.Should().HaveCount(2);
        rows[0]["src"].Should().Be("f:1");
        rows[1]["src"].Should().Be("s:1");
    }

    private void InsertNode(string id, string kind, Dictionary<string, object> props)
    {
        using var cmd = _conn.CreateCommand();
        cmd.CommandText = "INSERT INTO nodes (id, kind, name, path, file_path, properties) VALUES (@id, @kind, json_extract(@props, '$.name'), json_extract(@props, '$.path'), json_extract(@props, '$.file_path'), jsonb_remove(jsonb(@props), '$.name', '$.path', '$.file_path'))";
        cmd.Parameters.AddWithValue("@id", id);
        cmd.Parameters.AddWithValue("@kind", GraphKindCodec.EncodeNodeKind(kind));
        cmd.Parameters.AddWithValue("@props", JsonSerializer.Serialize(props));
        cmd.ExecuteNonQuery();
    }

    private void InsertEdge(string fromId, string toId, string kind)
    {
        using var cmd = _conn.CreateCommand();
        cmd.CommandText = "INSERT INTO edges (from_id, to_id, kind, properties) VALUES ((SELECT nid FROM nodes WHERE id = @from), (SELECT nid FROM nodes WHERE id = @to), @kind, jsonb('{}'))";
        cmd.Parameters.AddWithValue("@from", fromId);
        cmd.Parameters.AddWithValue("@to", toId);
        cmd.Parameters.AddWithValue("@kind", GraphKindCodec.EncodeRelKind(kind));
        cmd.ExecuteNonQuery();
    }

    private string ExplainPlan(string sql)
    {
        using var cmd = _conn.CreateCommand();
        cmd.CommandText = "EXPLAIN QUERY PLAN " + sql;
        using var reader = cmd.ExecuteReader();
        var details = new List<string>();
        while (reader.Read())
        {
            details.Add(reader.GetString(3));
        }
        return string.Join(" | ", details);
    }

    private List<Dictionary<string, object?>> Execute(string sql, IReadOnlyDictionary<string, object?> parameters)
    {
        using var cmd = _conn.CreateCommand();
        cmd.CommandText = sql;
        foreach (var (k, v) in parameters)
        {
            cmd.Parameters.AddWithValue("@" + k, v ?? DBNull.Value);
        }

        using var reader = cmd.ExecuteReader();
        var list = new List<Dictionary<string, object?>>();
        while (reader.Read())
        {
            var dict = new Dictionary<string, object?>();
            for (var i = 0; i < reader.FieldCount; i++)
            {
                dict[reader.GetName(i)] = reader.IsDBNull(i) ? null : reader.GetValue(i);
            }
            list.Add(dict);
        }
        return list;
    }
}
