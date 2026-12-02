using CodeExplorer.Core.Parser.Sql.Ast;
using CodeExplorer.Core.Parser.Sql.Tokens;
using Superpower;
using Superpower.Model;

namespace CodeExplorer.Core.Parser.Sql.Dialects;

public abstract partial class BaseSqlParser : ISqlDialectParser
{
    public abstract SqlDialect Dialect { get; }

    public virtual bool IsTableValuedFunction(string name)
    {
        var lower = name.ToLowerInvariant();
        return lower is "json_each" or "json_tree" or "string_split" or "openjson" or "generate_series"
            or "unnest" or "external_query" or "table_function" or "json_table"
            or "jsonb_array_elements" or "jsonb_to_recordset" or "jsonb_each" or "string_to_array"
            or "numbers" or "remote" or "cluster" or "s3" or "xmltable";
    }

    public virtual bool IsDialectKeyword(string token)
    {
        var lower = token.ToLowerInvariant();
        return lower is "only" or "final" or "sample" or "lateral" or "dual" or "system" or "as" or "using" or "exist" or "exists"
            or "set" or "where" or "on" or "values" or "matched" or "statistics" or "cascade";
    }

    public virtual bool IsTemporaryTable(string name)
    {
        var lower = name.ToLowerInvariant();
        return lower.StartsWith('#') || lower.StartsWith('@') ||
               lower.StartsWith("temp_", StringComparison.OrdinalIgnoreCase) ||
               lower.StartsWith("tmp_", StringComparison.OrdinalIgnoreCase);
    }

    public static string CleanIdentifier(string raw)
    {
        if (string.IsNullOrWhiteSpace(raw)) return string.Empty;
        var trimmed = raw.Trim().Trim('[', ']', '"', '`', '\'', '{', '}', '$', ' ');

        if ((trimmed.StartsWith("${") && trimmed.EndsWith("}")) ||
            (trimmed.StartsWith("{{") && trimmed.EndsWith("}}")) ||
            (trimmed.StartsWith("{") && trimmed.EndsWith("}")))
        {
            var inner = trimmed.Trim('$', '{', '}').Trim();
            if (ConstantRegistry.TryResolve(null, inner, out var resolved) && !string.IsNullOrWhiteSpace(resolved))
            {
                trimmed = resolved;
            }
            else
            {
                trimmed = inner;
            }
        }

        return trimmed.Trim('[', ']', '"', '`', '\'', '{', '}', '$', ' ');
    }

    public static (string? Database, string? Schema, string Table) ParseTableIdentifier(string raw)
    {
        if (string.IsNullOrWhiteSpace(raw)) return (null, null, string.Empty);

        var trimmed = raw.Trim().TrimEnd(';');

        // If entire token is wrapped in ${...} or {{...}} or {...}, unwrap before splitting on dot
        if ((trimmed.StartsWith("${") && trimmed.EndsWith("}")) ||
            (trimmed.StartsWith("{{") && trimmed.EndsWith("}}")) ||
            (trimmed.StartsWith("{") && trimmed.EndsWith("}")))
        {
            var inner = trimmed.Trim('$', '{', '}').Trim();
            if (ConstantRegistry.TryResolve(null, inner, out var resolved) && !string.IsNullOrWhiteSpace(resolved))
            {
                trimmed = resolved;
            }
            else
            {
                trimmed = inner;
            }
        }

        var parts = trimmed.Split('.')
            .Select(CleanIdentifier)
            .Where(p => !string.IsNullOrEmpty(p))
            .ToArray();

        if (parts.Length >= 3)
        {
            return (parts[0], parts[1], parts[2]);
        }
        if (parts.Length == 2)
        {
            return (null, parts[0], parts[1]);
        }
        if (parts.Length == 1 && parts[0].Length > 6)
        {
            if (parts[0].StartsWith("PUBLIC", StringComparison.Ordinal) && char.IsLower(parts[0][6]))
            {
                return (null, "PUBLIC", parts[0][6..]);
            }
            if (parts[0].StartsWith("DBO", StringComparison.Ordinal) && char.IsLower(parts[0][3]))
            {
                return (null, "DBO", parts[0][3..]);
            }
        }
        return (null, null, parts.Length > 0 ? parts[0] : string.Empty);
    }

    public SqlScriptAst Parse(string sqlText)
    {
        if (TryParse(sqlText, out var script, out _))
        {
            return script!;
        }
        return new SqlScriptAst([]);
    }

    public bool TryParse(string sqlText, out SqlScriptAst? script, out string? errorMessage)
    {
        script = null;
        errorMessage = null;

        if (string.IsNullOrWhiteSpace(sqlText))
        {
            script = new SqlScriptAst([]);
            return true;
        }

        const string TokenizationFailedMessage = "Tokenization failed.";
        if (!SqlTokenizer.TryTokenizeFast(sqlText, out var tokens))
        {
            errorMessage = TokenizationFailedMessage;
            return false;
        }

        try
        {
            var statements = ParseStatements(tokens);
            script = new SqlScriptAst(statements);
            return true;
        }
        catch (Exception ex)
        {
            errorMessage = $"Parsing failed: {ex.Message}";
            return false;
        }
    }

    protected virtual List<SqlStatementAst> ParseStatements(TokenList<SqlToken> tokens) =>
        ParseStatements(tokens.ToArray());

    private List<SqlStatementAst> ParseStatements(Token<SqlToken>[] tokens)
    {
        const string beginKeyword = "BEGIN";
        const string endKeyword = "END";
        var statements = new List<SqlStatementAst>();
        var reader = new SqlTokenReader(tokens);

        while (!reader.IsAtEnd)
        {
            reader.SkipSemicolons();
            if (reader.IsAtEnd) break;

            if (reader.CurrentEqualsIgnoreCase(beginKeyword) ||
                reader.CurrentEqualsIgnoreCase(endKeyword) ||
                (Dialect == SqlDialect.TSql && reader.CurrentEqualsIgnoreCase(GoBatchSeparator)))
            {
                reader.Advance();
                continue;
            }

            var posBefore = reader.Position;
            var stmt = TryParseNextStatement(reader);
            if (stmt != null)
            {
                statements.Add(stmt);
                if (reader.Position == posBefore)
                {
                    reader.Advance();
                }
            }
            else
            {
                var isPrivilegeStmt = reader.CurrentEqualsIgnoreCase(GrantKeyword) ||
                                      reader.CurrentEqualsIgnoreCase(RevokeKeyword) ||
                                      reader.CurrentEqualsIgnoreCase(DenyKeyword);
                if (reader.Position == posBefore)
                {
                    reader.Advance();
                }
                // T-SQL scripts frequently omit semicolons (IF/WHILE/DECLARE/PRINT followed directly by DML),
                // but privilege statements (GRANT/REVOKE/DENY SELECT, INSERT, UPDATE ON ...) must be skipped cleanly.
                if (Dialect != SqlDialect.TSql || isPrivilegeStmt)
                {
                    reader.SkipToNextStatement();
                }
            }
        }

        return statements;
    }

    private SqlStatementAst? TryParseNextStatement(SqlTokenReader reader)
    {
        // 0. Skip optional EXPLAIN [ANALYZE | VERBOSE | (...)] prefix
        if (reader.CurrentEqualsIgnoreCase(ExplainKeyword))
        {
            reader.Advance();
            while (!reader.IsAtEnd &&
                   reader.Current.Kind is not (SqlToken.Select or SqlToken.Insert or SqlToken.Update or SqlToken.Delete or SqlToken.Merge or SqlToken.With or SqlToken.Semicolon))
            {
                if (reader.Match(SqlToken.LParen))
                {
                    reader.SkipToMatchingRightParen();
                    continue;
                }
                reader.Advance();
            }
        }

        // 1. Check for WITH (CTEs)
        var ctes = new List<SqlCteAst>();
        var cteNames = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        if (reader.Match(SqlToken.With))
        {
            reader.Match(SqlToken.Recursive); // optional RECURSIVE

            do
            {
                var cte = ParseSingleCte(reader, cteNames);
                if (cte != null)
                {
                    ctes.Add(cte);
                    cteNames.Add(cte.Name);
                }
            }
            while (reader.Match(SqlToken.Comma));
        }

        // Unwrap parenthesized top-level query: (SELECT ...) UNION (SELECT ...)
        while (reader.Current.Kind == SqlToken.LParen)
        {
            reader.Advance();
        }

        // 2. Dispatch based on initial keyword
        var token = reader.Current;

        switch (token.Kind)
        {
            case SqlToken.Select:
                return ParseSelect(reader, ctes, cteNames);

            case SqlToken.Insert:
            case SqlToken.Replace:
                return ParseInsert(reader, ctes, cteNames);

            case SqlToken.Update:
                return ParseUpdate(reader, ctes, cteNames);

            case SqlToken.Delete:
                return ParseDelete(reader, ctes, cteNames);

            case SqlToken.Merge:
                return ParseMerge(reader, ctes, cteNames);

            case SqlToken.Create:
                return ParseCreate(reader, ctes, cteNames);

            case SqlToken.Alter:
                return ParseAlter(reader);

            case SqlToken.Drop:
                return ParseDrop(reader);

            case SqlToken.Truncate:
                return ParseTruncate(reader);

            case SqlToken.Exec:
            case SqlToken.Execute:
            case SqlToken.Call:
                return ParseExec(reader);

            default:
                return null;
        }
    }

    private SqlCteAst? ParseSingleCte(SqlTokenReader reader, HashSet<string> existingCteNames)
    {
        var nameToken = reader.ReadIdentifierOrString();
        if (nameToken == null) return null;
        var cteName = CleanIdentifier(nameToken);
        var scopedCteNames = new HashSet<string>(existingCteNames, StringComparer.OrdinalIgnoreCase) { cteName };

        var columns = new List<string>();
        if (reader.Match(SqlToken.LParen))
        {
            while (!reader.IsAtEnd && !reader.Match(SqlToken.RParen))
            {
                var posBefore = reader.Position;
                var col = reader.ReadIdentifierOrString();
                if (!string.IsNullOrEmpty(col)) columns.Add(CleanIdentifier(col));
                reader.Match(SqlToken.Comma);
                if (reader.Position == posBefore)
                {
                    reader.Advance();
                }
            }
        }

        if (!reader.Match(SqlToken.As)) return null;

        // Skip optional MATERIALIZED / NOT MATERIALIZED
        if (reader.Current.ToStringValue().Equals("MATERIALIZED", StringComparison.OrdinalIgnoreCase))
        {
            reader.Advance();
        }
        else if (reader.Match(SqlToken.Not))
        {
            if (reader.Current.ToStringValue().Equals("MATERIALIZED", StringComparison.OrdinalIgnoreCase))
            {
                reader.Advance();
            }
        }

        if (!reader.Match(SqlToken.LParen)) return null;

        // Parse inner CTE statement (SELECT or data-modifying CTE: INSERT/UPDATE/DELETE/MERGE)
        SqlStatementAst? innerStmt = reader.Current.Kind switch
        {
            SqlToken.Insert or SqlToken.Replace => ParseInsert(reader, [], scopedCteNames),
            SqlToken.Update => ParseUpdate(reader, [], scopedCteNames),
            SqlToken.Delete => ParseDelete(reader, [], scopedCteNames),
            SqlToken.Merge => ParseMerge(reader, [], scopedCteNames),
            SqlToken.With => TryParseNextStatement(reader),
            _ => ParseSelect(reader, [], scopedCteNames)
        };
        reader.SkipToMatchingRightParen();

        return new SqlCteAst(cteName, columns, innerStmt);
    }

    private const string GoBatchSeparator = "GO";
    private const string LateralKeyword = "LATERAL";
    private const string TopKeyword = "TOP";
    private const string PercentKeyword = "PERCENT";
    private const string GrantKeyword = "GRANT";
    private const string RevokeKeyword = "REVOKE";
    private const string DenyKeyword = "DENY";
    private const string ExplainKeyword = "EXPLAIN";

    private bool IsStatementTerminator(SqlTokenReader reader) =>
        reader.Current.Kind == SqlToken.Semicolon ||
        (Dialect == SqlDialect.TSql && reader.CurrentEqualsIgnoreCase(GoBatchSeparator));

    private SqlSelectStatementAst ParseSelect(SqlTokenReader reader, List<SqlCteAst> ctes, HashSet<string> cteNames)
    {
        reader.Match(SqlToken.Select);
        reader.Match(SqlToken.Distinct);
        reader.Match(SqlToken.All);

        var tables = new List<SqlTableRefAst>();
        var joins = new List<SqlTableRefAst>();
        var seenFrom = false;

        // Scan until FROM, or semicolon, or end
        var depth = 0;
        while (!reader.IsAtEnd)
        {
            if (reader.Match(SqlToken.LParen))
            {
                depth++;
                continue;
            }
            if (reader.Match(SqlToken.RParen))
            {
                if (depth > 0) depth--;
                else
                {
                    reader.Backtrack();
                    break;
                }
                continue;
            }

            if (depth == 0)
            {
                if (reader.Match(SqlToken.From))
                {
                    seenFrom = true;
                    var fromTables = ParseTableReferenceList(reader, cteNames, isWriteTarget: false);
                    tables.AddRange(fromTables);
                }
                else if (reader.Match(SqlToken.Join) ||
                         (reader.MatchAny(SqlToken.Inner, SqlToken.Left, SqlToken.Right, SqlToken.Full, SqlToken.Cross, SqlToken.Natural, SqlToken.Outer, SqlToken.StraightJoin) && reader.Match(SqlToken.Join)))
                {
                    var joinTables = ParseTableReferenceList(reader, cteNames, isWriteTarget: false);
                    joins.AddRange(joinTables);
                }
                else if (reader.MatchAny(SqlToken.Union, SqlToken.Intersect, SqlToken.Except))
                {
                    reader.Match(SqlToken.All);
                    while (reader.Match(SqlToken.LParen)) { }
                    if (reader.Current.Kind == SqlToken.Select)
                    {
                        var nextSelect = ParseSelect(reader, [], cteNames);
                        tables.AddRange(nextSelect.Tables);
                        joins.AddRange(nextSelect.Joins);
                    }
                    break;
                }
                else if (IsStatementTerminator(reader) ||
                         (seenFrom && reader.Current.Kind is SqlToken.Order or SqlToken.Group or SqlToken.Having or SqlToken.Limit or SqlToken.Offset))
                {
                    break;
                }
                else
                {
                    reader.Advance();
                }
            }
            else if (reader.Current.Kind == SqlToken.Select)
            {
                var nestedSelect = ParseSelect(reader, [], cteNames);
                tables.AddRange(nestedSelect.Tables);
                joins.AddRange(nestedSelect.Joins);
            }
            else
            {
                reader.Advance();
            }
        }

        return new SqlSelectStatementAst(tables, joins) { Ctes = ctes };
    }

    private SqlInsertStatementAst ParseInsert(SqlTokenReader reader, List<SqlCteAst> ctes, HashSet<string> cteNames)
    {
        const string ignoreModifier = "IGNORE";
        reader.MatchAny(SqlToken.Insert, SqlToken.Replace);
        if (reader.Match(SqlToken.Or))
        {
            reader.ReadIdentifierOrString();
        }
        else if (reader.CurrentEqualsIgnoreCase(ignoreModifier))
        {
            reader.Advance();
        }
        reader.Match(SqlToken.Into);

        var targetTable = ParseSingleTableReference(reader, cteNames, isWriteTarget: true);

        // Optional SELECT subquery (stop at enclosing CTE closing paren at depth 0)
        SqlStatementAst? sourceQuery = null;
        var depth = 0;
        while (!reader.IsAtEnd && !IsStatementTerminator(reader))
        {
            if (reader.Match(SqlToken.LParen))
            {
                depth++;
                continue;
            }
            if (reader.Match(SqlToken.RParen))
            {
                if (depth > 0)
                {
                    depth--;
                    continue;
                }
                reader.Backtrack();
                break;
            }
            if (reader.Current.Kind == SqlToken.Select)
            {
                sourceQuery = ParseSelect(reader, [], cteNames);
                break;
            }
            reader.Advance();
        }

        return new SqlInsertStatementAst(targetTable ?? new SqlTableRefAst(null, null, ""), sourceQuery) { Ctes = ctes };
    }

    private SqlUpdateStatementAst ParseUpdate(SqlTokenReader reader, List<SqlCteAst> ctes, HashSet<string> cteNames)
    {
        reader.Match(SqlToken.Update);
        if (reader.Match(SqlToken.Or))
        {
            reader.ReadIdentifierOrString();
        }

        var targetTable = ParseSingleTableReference(reader, cteNames, isWriteTarget: true);
        var fromTables = new List<SqlTableRefAst>();

        var depth = 0;
        while (!reader.IsAtEnd && !IsStatementTerminator(reader))
        {
            if (reader.Match(SqlToken.LParen))
            {
                depth++;
                continue;
            }
            if (reader.Match(SqlToken.RParen))
            {
                if (depth > 0)
                {
                    depth--;
                    continue;
                }
                reader.Backtrack();
                break;
            }
            if (depth == 0 && (reader.Match(SqlToken.From) || reader.Match(SqlToken.Join)))
            {
                fromTables.AddRange(ParseTableReferenceList(reader, cteNames, isWriteTarget: false));
            }
            else if (reader.Current.Kind == SqlToken.Select)
            {
                var sub = ParseSelect(reader, [], cteNames);
                fromTables.AddRange(sub.Tables);
                fromTables.AddRange(sub.Joins);
            }
            else
            {
                reader.Advance();
            }
        }

        targetTable = ResolveAliasedWriteTarget(targetTable, fromTables);
        return new SqlUpdateStatementAst(targetTable ?? new SqlTableRefAst(null, null, ""), fromTables) { Ctes = ctes };
    }

    private static SqlTableRefAst? ResolveAliasedWriteTarget(SqlTableRefAst? targetTable, List<SqlTableRefAst> sourceTables)
    {
        if (targetTable == null || !string.IsNullOrEmpty(targetTable.Schema) || !string.IsNullOrEmpty(targetTable.Database))
        {
            return targetTable;
        }

        for (var i = 0; i < sourceTables.Count; i++)
        {
            var src = sourceTables[i];
            if (!string.IsNullOrEmpty(src.Alias) &&
                src.Alias.Equals(targetTable.TableName, StringComparison.OrdinalIgnoreCase))
            {
                sourceTables.RemoveAt(i);
                return src with { IsWriteTarget = true };
            }
        }

        return targetTable;
    }

    private SqlDeleteStatementAst ParseDelete(SqlTokenReader reader, List<SqlCteAst> ctes, HashSet<string> cteNames)
    {
        reader.Match(SqlToken.Delete);
        if (reader.CurrentEqualsIgnoreCase(TopKeyword))
        {
            reader.Advance();
            if (reader.Match(SqlToken.LParen))
            {
                reader.SkipToMatchingRightParen();
            }
            else if (!reader.IsAtEnd)
            {
                reader.Advance();
            }
            if (reader.CurrentEqualsIgnoreCase(PercentKeyword))
            {
                reader.Advance();
            }
        }

        reader.Match(SqlToken.From);

        var targetTable = ParseSingleTableReference(reader, cteNames, isWriteTarget: true);
        var usingTables = new List<SqlTableRefAst>();

        var depth = 0;
        while (!reader.IsAtEnd && !IsStatementTerminator(reader))
        {
            if (reader.Match(SqlToken.LParen))
            {
                depth++;
                continue;
            }
            if (reader.Match(SqlToken.RParen))
            {
                if (depth > 0)
                {
                    depth--;
                    continue;
                }
                reader.Backtrack();
                break;
            }
            if (depth == 0 && (reader.Match(SqlToken.Using) || reader.Match(SqlToken.From) || reader.Match(SqlToken.Join)))
            {
                usingTables.AddRange(ParseTableReferenceList(reader, cteNames, isWriteTarget: false));
            }
            else if (reader.Current.Kind == SqlToken.Select)
            {
                var sub = ParseSelect(reader, [], cteNames);
                usingTables.AddRange(sub.Tables);
                usingTables.AddRange(sub.Joins);
            }
            else
            {
                reader.Advance();
            }
        }

        targetTable = ResolveAliasedWriteTarget(targetTable, usingTables);
        return new SqlDeleteStatementAst(targetTable ?? new SqlTableRefAst(null, null, ""), usingTables) { Ctes = ctes };
    }

    private SqlMergeStatementAst ParseMerge(SqlTokenReader reader, List<SqlCteAst> ctes, HashSet<string> cteNames)
    {
        reader.Match(SqlToken.Merge);
        reader.Match(SqlToken.Into);

        var targetTable = ParseSingleTableReference(reader, cteNames, isWriteTarget: true);
        SqlTableRefAst? sourceTable = null;

        var depth = 0;
        while (!reader.IsAtEnd && !IsStatementTerminator(reader))
        {
            if (reader.Match(SqlToken.LParen))
            {
                depth++;
                continue;
            }
            if (reader.Match(SqlToken.RParen))
            {
                if (depth > 0)
                {
                    depth--;
                    continue;
                }
                reader.Backtrack();
                break;
            }
            if (depth == 0 && reader.Match(SqlToken.Using))
            {
                sourceTable = ParseSingleTableReference(reader, cteNames, isWriteTarget: false);
                break;
            }
            reader.Advance();
        }

        return new SqlMergeStatementAst(targetTable ?? new SqlTableRefAst(null, null, ""), sourceTable) { Ctes = ctes };
    }

    private SqlAlterTableStatementAst? ParseAlter(SqlTokenReader reader) => ParseAlterTableExtended(reader);

    private SqlDropStatementAst? ParseDrop(SqlTokenReader reader)
    {
        reader.Match(SqlToken.Drop);
        reader.Match(SqlToken.Temporary);
        SqlDropObjectType dropType;
        if (reader.Match(SqlToken.Table))
        {
            dropType = SqlDropObjectType.Table;
        }
        else if (reader.Match(SqlToken.View))
        {
            dropType = SqlDropObjectType.View;
        }
        else if (reader.MatchAny(SqlToken.Procedure, SqlToken.Proc))
        {
            dropType = SqlDropObjectType.Procedure;
        }
        else if (reader.Match(SqlToken.Function))
        {
            dropType = SqlDropObjectType.Function;
        }
        else
        {
            var raw = reader.ReadIdentifierOrString();
            dropType = raw?.ToUpperInvariant() switch
            {
                "DATABASE" => SqlDropObjectType.Database,
                "SCHEMA" => SqlDropObjectType.Schema,
                "INDEX" => SqlDropObjectType.Index,
                "VIEW" => SqlDropObjectType.View,
                "PROCEDURE" => SqlDropObjectType.Procedure,
                "FUNCTION" => SqlDropObjectType.Function,
                _ => SqlDropObjectType.Table
            };
        }

        if (reader.Match(SqlToken.If))
        {
            if (!reader.Match(SqlToken.Exists) && !reader.IsAtEnd && reader.Current.ToStringValue().Equals("EXIST", StringComparison.OrdinalIgnoreCase))
            {
                reader.Advance();
            }
        }

        var target = ParseSingleTableReference(reader, [], isWriteTarget: true);
        if (target == null) return null;

        return new SqlDropStatementAst(dropType, target);
    }

    private SqlTruncateStatementAst? ParseTruncate(SqlTokenReader reader)
    {
        reader.Match(SqlToken.Truncate);
        reader.Match(SqlToken.Table);

        var target = ParseSingleTableReference(reader, [], isWriteTarget: true);
        if (target == null) return null;

        return new SqlTruncateStatementAst(target);
    }

    private SqlExecStatementAst? ParseExec(SqlTokenReader reader)
    {
        reader.MatchAny(SqlToken.Exec, SqlToken.Execute, SqlToken.Call);
        var procToken = reader.ReadMultipartIdentifier();
        if (string.IsNullOrEmpty(procToken)) return null;

        var (db, schema, procName) = ParseTableIdentifier(procToken);
        return new SqlExecStatementAst(new SqlProcRefAst(db, schema, procName));
    }

    private List<SqlTableRefAst> ParseTableReferenceList(SqlTokenReader reader, HashSet<string> cteNames, bool isWriteTarget)
    {
        var list = new List<SqlTableRefAst>();
        do
        {
            var table = ParseSingleTableReference(reader, cteNames, isWriteTarget, list);
            if (table != null)
            {
                list.Add(table);
            }
        }
        while (reader.Match(SqlToken.Comma));

        return list;
    }

    private SqlTableRefAst? ParseSingleTableReference(
        SqlTokenReader reader,
        HashSet<string> cteNames,
        bool isWriteTarget,
        List<SqlTableRefAst>? derivedTablesCollector = null)
    {
        // 1. Skip dialect modifiers like ONLY / LATERAL (Postgres) or FINAL/SAMPLE (ClickHouse)
        while (reader.Match(SqlToken.Only) || reader.CurrentEqualsIgnoreCase(LateralKeyword))
        {
            if (reader.CurrentEqualsIgnoreCase(LateralKeyword))
            {
                reader.Advance();
            }
        }

        // 2. Check for Subquery: FROM (SELECT ...) [AS] alias or Parenthesized Join: FROM (a JOIN b ON ...)
        if (reader.Match(SqlToken.LParen))
        {
            if (reader.Current.Kind == SqlToken.Select)
            {
                var subquery = ParseSelect(reader, [], cteNames);
                derivedTablesCollector?.AddRange(subquery.Tables);
                derivedTablesCollector?.AddRange(subquery.Joins);
                reader.SkipToMatchingRightParen();
                // Consume optional alias
                reader.Match(SqlToken.As);
                reader.ReadIdentifierOrString();
                return null; // Derived table, physical tables added via derivedTablesCollector
            }

            if (derivedTablesCollector != null)
            {
                var firstInner = ParseSingleTableReference(reader, cteNames, isWriteTarget, derivedTablesCollector);
                if (firstInner != null) derivedTablesCollector.Add(firstInner);

                var innerDepth = 1;
                while (!reader.IsAtEnd && innerDepth > 0)
                {
                    if (reader.Match(SqlToken.LParen))
                    {
                        innerDepth++;
                        continue;
                    }
                    if (reader.Match(SqlToken.RParen))
                    {
                        innerDepth--;
                        continue;
                    }
                    if (innerDepth == 1 && (reader.Match(SqlToken.Join) ||
                        (reader.MatchAny(SqlToken.Inner, SqlToken.Left, SqlToken.Right, SqlToken.Full, SqlToken.Cross, SqlToken.Natural, SqlToken.Outer, SqlToken.StraightJoin) && reader.Match(SqlToken.Join))))
                    {
                        derivedTablesCollector.AddRange(ParseTableReferenceList(reader, cteNames, isWriteTarget: false));
                        continue;
                    }
                    if (reader.Current.Kind == SqlToken.Select)
                    {
                        var sub = ParseSelect(reader, [], cteNames);
                        derivedTablesCollector.AddRange(sub.Tables);
                        derivedTablesCollector.AddRange(sub.Joins);
                        continue;
                    }
                    reader.Advance();
                }
                return null;
            }

            reader.SkipToMatchingRightParen();
            return null;
        }

        // 3. Read table identifier (which could be multipart: db.schema.table)
        var rawIdent = reader.ReadMultipartIdentifier();
        if (string.IsNullOrWhiteSpace(rawIdent))
        {
            return null;
        }

        var (db, schema, tableName) = ParseTableIdentifier(rawIdent);
        if (string.IsNullOrWhiteSpace(tableName))
        {
            return null;
        }

        // Check if followed by '(' -> if not write target, check if TVF or hint like (NOLOCK)
        if (!isWriteTarget && reader.Match(SqlToken.LParen))
        {
            if (IsTableValuedFunction(tableName))
            {
                reader.SkipToMatchingRightParen();
                return null; // Function call, not a table
            }
            reader.SkipToMatchingRightParen();
        }

        // 4. Validate Table Name against TVFs, CTEs, Temporary markers, and Keywords
        if (IsTableValuedFunction(tableName) ||
            IsDialectKeyword(tableName) ||
            IsDialectKeyword(rawIdent) ||
            cteNames.Contains(tableName) ||
            IsTemporaryTable(tableName))
        {
            return null;
        }

        // Consume optional alias: [AS] alias
        string? alias = null;
        if (reader.Match(SqlToken.As))
        {
            alias = reader.ReadIdentifierOrString();
        }
        else if (reader.Current.Kind is SqlToken.Identifier or SqlToken.QuotedIdentifier)
        {
            // In SQL: FROM table alias
            if (!IsClauseStart(reader.Current.Kind))
            {
                alias = reader.ReadIdentifierOrString();
            }
        }

        // Consume optional table hint: WITH (NOLOCK)
        if (reader.Match(SqlToken.With))
        {
            if (reader.Match(SqlToken.LParen))
            {
                reader.SkipToMatchingRightParen();
            }
        }

        // Consume ClickHouse FINAL or SAMPLE if present
        if (reader.Match(SqlToken.Final)) { }
        if (reader.Match(SqlToken.Sample)) { reader.ReadIdentifierOrString(); }

        return new SqlTableRefAst(db, schema, tableName, alias, IsTemporaryTable(tableName), false, false, isWriteTarget);
    }

    private static bool IsClauseStart(SqlToken token) => token is
        SqlToken.Where or SqlToken.Join or SqlToken.Inner or SqlToken.Left or SqlToken.Right
        or SqlToken.Full or SqlToken.Cross or SqlToken.Outer or SqlToken.Natural or SqlToken.On
        or SqlToken.Using or SqlToken.Group or SqlToken.Having or SqlToken.Order or SqlToken.Limit
        or SqlToken.Offset or SqlToken.Union or SqlToken.Intersect or SqlToken.Except or SqlToken.Semicolon;
}
