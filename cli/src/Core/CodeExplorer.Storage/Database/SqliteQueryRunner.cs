using System.Diagnostics;
using System.Reflection;
using System.Text.RegularExpressions;
using Microsoft.Data.Sqlite;
using Microsoft.Extensions.Logging;

namespace CodeExplorer.Core.Database;

internal static class SqliteQueryRunner
{
    private const string ParamPrefix = "@";
    private const string SpaceSingle = " ";
    private const string Ellipsis = "...";
    private const string TimeoutWord = "timeout";

    private static readonly Regex WhitespaceCollapseRegex = new(@"\s+", RegexOptions.Compiled, TimeSpan.FromMilliseconds(250));

    public static async Task<TResult> ExecuteReaderAsync<TResult>(
        SqliteConnection conn,
        string originalQuery,
        string sql,
        IReadOnlyDictionary<string, object?> sqlParams,
        int commandTimeoutSeconds,
        ILogger logger,
        Func<SqliteDataReader, CancellationToken, Task<TResult>> readerFunc,
        Stopwatch sw,
        CancellationToken cancellationToken)
    {
        cancellationToken.ThrowIfCancellationRequested();
        try
        {
            await using var cmd = conn.CreateCommand();
            cmd.CommandTimeout = commandTimeoutSeconds;
            cmd.CommandText = sql;

            foreach (var (k, v) in sqlParams)
            {
                cmd.Parameters.AddWithValue(ParamPrefix + k, v ?? DBNull.Value);
            }

            using var timeoutCts = commandTimeoutSeconds > 0
                ? new CancellationTokenSource(TimeSpan.FromSeconds(commandTimeoutSeconds))
                : null;
            using var linkedCts = timeoutCts != null
                ? CancellationTokenSource.CreateLinkedTokenSource(cancellationToken, timeoutCts.Token)
                : null;
            var effectiveCt = linkedCts?.Token ?? cancellationToken;

            await using var reader = await cmd.ExecuteReaderAsync(effectiveCt);
            var result = await readerFunc(reader, effectiveCt);
            sw.Stop();

            logger.LogDebug("[Database   ] Completed in {ElapsedMs:F1}ms: {QueryPreview}",
                sw.Elapsed.TotalMilliseconds, GetQueryPreview(originalQuery));

            return result;
        }
        catch (Exception ex) when (!cancellationToken.IsCancellationRequested && (ex is OperationCanceledException or SqliteException { SqliteErrorCode: 5 or 9 } || ex.Message.Contains(TimeoutWord, StringComparison.OrdinalIgnoreCase)))
        {
            sw.Stop();
            logger.LogError(ex, "[Database   ] Query timed out after {ElapsedMs:F1}ms (limit: {Timeout}s): {QueryPreview}",
                sw.Elapsed.TotalMilliseconds, commandTimeoutSeconds, GetQueryPreview(originalQuery));
            throw new TimeoutException($"Query execution timed out after {commandTimeoutSeconds} seconds. Consider narrowing filters or bounding traversal depth.", ex);
        }
    }

    public static string GetQueryPreview(string query)
    {
        var singleLine = WhitespaceCollapseRegex.Replace(query.Trim(), SpaceSingle);
        return singleLine.Length > 80 ? singleLine[..77] + Ellipsis : singleLine;
    }

    public static Dictionary<string, object?> ExtractParameters(object? parameters)
    {
        if (parameters == null) return new Dictionary<string, object?>(StringComparer.OrdinalIgnoreCase);
        if (parameters is Dictionary<string, object?> dict) return dict;
        if (parameters is IReadOnlyDictionary<string, object?> roDict)
            return roDict.ToDictionary(k => k.Key, v => v.Value, StringComparer.OrdinalIgnoreCase);
        if (parameters is IDictionary<string, object> idict)
            return idict.ToDictionary(k => k.Key, v => (object?)v.Value, StringComparer.OrdinalIgnoreCase);
        if (parameters is IReadOnlyDictionary<string, string> strDict)
            return strDict.ToDictionary(k => k.Key, v => (object?)v.Value, StringComparer.OrdinalIgnoreCase);

        var result = new Dictionary<string, object?>(StringComparer.OrdinalIgnoreCase);
        foreach (var prop in parameters.GetType().GetProperties(BindingFlags.Public | BindingFlags.Instance))
        {
            result[prop.Name] = prop.GetValue(parameters);
        }

        return result;
    }

    public static List<Relationship> DeduplicateAndMergeRelationships(List<Relationship> rels)
    {
        if (rels.Count <= 1) return rels;

        var unique = new List<Relationship>(rels.Count);
        var byKey = new Dictionary<(string From, string To, RelationshipKind Kind), Relationship>(rels.Count);

        foreach (var rel in rels)
        {
            var key = (rel.From, rel.To, rel.Kind);
            if (!byKey.TryGetValue(key, out var existing))
            {
                byKey[key] = rel;
                unique.Add(rel);
            }
            else if (rel.HasTelemetry)
            {
                EvidenceProvenanceHelper.MergeRelationships(existing, rel);
            }
        }

        return unique;
    }

    public static async Task<(Dictionary<string, long> NodeCounts, Dictionary<string, long> RelationshipCounts)?> ReadEntityKindCountsAsync(
        SqliteConnection conn,
        CancellationToken cancellationToken)
    {
        var topicKindId = GraphKindCodec.EncodeNodeKind(NodeKind.Topic);
        var nodes = new Dictionary<string, long>(StringComparer.OrdinalIgnoreCase);
        await using (var cmd = conn.CreateCommand())
        {
            cmd.CommandText = $"""
                SELECT ce_node_kind(n.kind), count(n.rowid)
                FROM nodes n
                WHERE n.kind != {topicKindId}
                GROUP BY n.kind
                UNION ALL
                SELECT ce_node_kind(t.kind), count(t.rowid)
                FROM nodes t
                WHERE t.kind = {topicKindId}
                  AND coalesce(json_extract(t.properties, '$.is_internal'), 'false') != 'true'
                  AND coalesce(json_extract(t.properties, '$.broker_type'), '') NOT IN ('mediatr', 'in-memory')
                GROUP BY t.kind;
                """;
            await using var reader = await cmd.ExecuteReaderAsync(cancellationToken);
            while (await reader.ReadAsync(cancellationToken))
            {
                var kind = reader.IsDBNull(0) ? string.Empty : reader.GetString(0);
                var cnt = reader.IsDBNull(1) ? 0L : reader.GetInt64(1);
                if (!string.IsNullOrEmpty(kind))
                {
                    nodes[kind] = nodes.GetValueOrDefault(kind, 0) + cnt;
                }
            }
        }

        var rels = new Dictionary<string, long>(StringComparer.OrdinalIgnoreCase);
        await using (var cmd = conn.CreateCommand())
        {
            cmd.CommandText = "SELECT ce_rel_kind(e.kind), count(e.rowid) FROM edges e GROUP BY e.kind;";
            await using var reader = await cmd.ExecuteReaderAsync(cancellationToken);
            while (await reader.ReadAsync(cancellationToken))
            {
                var kind = reader.IsDBNull(0) ? string.Empty : reader.GetString(0);
                var cnt = reader.IsDBNull(1) ? 0L : reader.GetInt64(1);
                if (!string.IsNullOrEmpty(kind))
                {
                    rels[kind] = cnt;
                }
            }
        }

        return (nodes, rels);
    }
}
