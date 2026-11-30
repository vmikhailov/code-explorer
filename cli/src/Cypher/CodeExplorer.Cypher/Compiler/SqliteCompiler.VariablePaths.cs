using System.Text;
using CodeExplorer.Cypher.Ast;
using CodeExplorer.Cypher.Common;

namespace CodeExplorer.Cypher.Compiler;

public partial class SqliteCompiler
{
    private void ProcessVariableLengthRel(
        RelationshipPattern rel,
        string relVar,
        NodePattern prevNode,
        string prevVar,
        NodePattern targetNode,
        string targetVar,
        bool prevDeclared,
        bool targetDeclared,
        bool isOptional,
        string joinKeyword,
        StringBuilder fromAndJoins,
        List<string> mainWhereConditions,
        List<OptionalWhereConjunct> optionalWhereExtra,
        bool isShortestPath = false,
        string? pathVariable = null)
    {
        var cteName = $"cte_rel_{_cteIndex++}";
        var minDepth = rel.Range?.Min ?? 1;
        var maxDepth = rel.Range?.Max;

        var isIncoming = rel.Direction == Direction.Incoming;
        var startNode = isIncoming ? targetNode : prevNode;
        var startVar = isIncoming ? targetVar : prevVar;
        var startDeclared = isIncoming ? targetDeclared : prevDeclared;
        var endNode = isIncoming ? prevNode : targetNode;
        var endVar = isIncoming ? prevVar : targetVar;
        var endDeclared = isIncoming ? prevDeclared : targetDeclared;

        var startFilterConditions = BuildAnchorFilterConditions(startNode, startVar, isOptional && !startDeclared);
        var endFilterConditions = BuildAnchorFilterConditions(endNode, endVar, isOptional && !endDeclared);

        var needsPathNodes = pathVariable != null;
        BuildVarLenRecursiveCte(cteName, rel, minDepth, maxDepth, startFilterConditions, endFilterConditions, needsPathNodes, startDeclared, endDeclared);

        var relOnConditions = BuildVarLenRelConditions(cteName, relVar, prevVar, targetVar, minDepth, maxDepth, isShortestPath);
        List<string> nodeOnConditions = [];

        DispatchVarLenHop(
            rel, cteName, relVar, prevNode, prevVar, targetNode, targetVar,
            prevDeclared, targetDeclared, isOptional, joinKeyword,
            fromAndJoins, optionalWhereExtra, relOnConditions, nodeOnConditions);
    }

    private const string SourceAnchorAlias = "_src_anc";
    private const string NeighborAnchorAlias = "_nbr_anc";

    private List<string> BuildAnchorFilterConditions(NodePattern node, string nodeVar, bool isOptional)
    {
        List<string> conditions = [];
        if (node.Labels.Count > 0 || node.Properties != null)
        {
            AddNodeFiltersToConditions(node, SourceAnchorAlias, conditions);
        }

        if (!isOptional && !string.IsNullOrEmpty(nodeVar) && !nodeVar.StartsWith("_n", StringComparison.Ordinal) && !_outerNodes.Contains(nodeVar))
        {
            List<Expression> conjuncts = [];
            foreach (var match in _query.Matches)
            {
                if (!match.IsOptional && match.Where?.Predicate != null)
                {
                    CollectTopLevelConjuncts(match.Where.Predicate, conjuncts);
                }
            }

            if (_query.Where?.Predicate != null)
            {
                CollectTopLevelConjuncts(_query.Where.Predicate, conjuncts);
            }

            foreach (var conj in conjuncts)
            {
                if (CanPushDownToAnchor(conj, nodeVar))
                {
                    var rewritten = RewriteVariable(conj, nodeVar, SourceAnchorAlias);
                    conditions.Add(VisitExpression(rewritten));
                }
            }

            foreach (var match in _query.Matches)
            {
                if (match.IsOptional) continue;
                foreach (var path in match.Paths)
                {
                    if (string.Equals(path.Head.Variable, nodeVar, StringComparison.OrdinalIgnoreCase) &&
                        (path.Head.Labels.Count > 0 || path.Head.Properties != null))
                    {
                        AddNodeFiltersToConditions(path.Head, SourceAnchorAlias, conditions);
                    }

                    var curNode = path.Head;
                    foreach (var step in path.Chain)
                    {
                        if (string.Equals(step.Target.Variable, nodeVar, StringComparison.OrdinalIgnoreCase) &&
                            (step.Target.Labels.Count > 0 || step.Target.Properties != null))
                        {
                            AddNodeFiltersToConditions(step.Target, SourceAnchorAlias, conditions);
                        }

                        if (step.Relationship.Range == null && step.Relationship.Direction != Direction.Undirected)
                        {
                            var leftMatches = string.Equals(curNode.Variable, nodeVar, StringComparison.OrdinalIgnoreCase);
                            var rightMatches = string.Equals(step.Target.Variable, nodeVar, StringComparison.OrdinalIgnoreCase);
                            if (leftMatches ^ rightMatches)
                            {
                                var nbrNode = leftMatches ? step.Target : curNode;
                                var nbrVar = nbrNode.Variable;
                                var nodeIsFrom = leftMatches
                                    ? step.Relationship.Direction != Direction.Incoming
                                    : step.Relationship.Direction == Direction.Incoming;

                                var nbrConds = new List<string>
                                {
                                    nodeIsFrom ? "_ae.from_id = _src_anc.nid" : "_ae.to_id = _src_anc.nid"
                                };

                                if (step.Relationship.RelationshipKinds.Count == 1)
                                {
                                    var k = step.Relationship.RelationshipKinds[0];
                                    var tName = k != RelationshipKind.Unspecified ? k.ToCypherType() : step.Relationship.Types[0];
                                    nbrConds.Add($"_ae.kind = {GraphKindCodec.EncodeRelKind(tName)}");
                                }
                                else if (step.Relationship.RelationshipKinds.Count > 1)
                                {
                                    var ks = string.Join(", ", step.Relationship.RelationshipKinds.Select((k, idx) =>
                                        GraphKindCodec.EncodeRelKind(k != RelationshipKind.Unspecified ? k.ToCypherType() : step.Relationship.Types[idx])));
                                    nbrConds.Add($"_ae.kind IN ({ks})");
                                }

                                AddNeighborNodeFilters(nbrNode, nbrVar, conjuncts, nbrConds);
                                var joinCol = nodeIsFrom ? "_ae.to_id" : "_ae.from_id";
                                conditions.Add($"EXISTS (SELECT 1 FROM edges _ae JOIN nodes _nbr_anc ON _nbr_anc.nid = {joinCol} WHERE {string.Join(" AND ", nbrConds.Distinct())})");
                            }
                        }

                        curNode = step.Target;
                    }
                }
            }
        }

        return conditions.Distinct().ToList();
    }

    private void AddNeighborNodeFilters(NodePattern nbrNode, string? nbrVar, List<Expression> conjuncts, List<string> nbrConds)
    {
        if (nbrNode.Labels.Count > 0 || nbrNode.Properties != null)
        {
            AddNodeFiltersToConditions(nbrNode, NeighborAnchorAlias, nbrConds);
        }

        if (string.IsNullOrEmpty(nbrVar) || nbrVar.StartsWith("_n", StringComparison.Ordinal))
        {
            return;
        }

        foreach (var match in _query.Matches)
        {
            if (match.IsOptional) continue;
            foreach (var path in match.Paths)
            {
                if (string.Equals(path.Head.Variable, nbrVar, StringComparison.OrdinalIgnoreCase) &&
                    (path.Head.Labels.Count > 0 || path.Head.Properties != null))
                {
                    AddNodeFiltersToConditions(path.Head, NeighborAnchorAlias, nbrConds);
                }
                foreach (var step in path.Chain)
                {
                    if (string.Equals(step.Target.Variable, nbrVar, StringComparison.OrdinalIgnoreCase) &&
                        (step.Target.Labels.Count > 0 || step.Target.Properties != null))
                    {
                        AddNodeFiltersToConditions(step.Target, NeighborAnchorAlias, nbrConds);
                    }
                }
            }
        }

        foreach (var conj in conjuncts)
        {
            if (CanPushDownToAnchor(conj, nbrVar))
            {
                var rewritten = RewriteVariable(conj, nbrVar, NeighborAnchorAlias);
                nbrConds.Add(VisitExpression(rewritten));
            }
        }
    }

    private static int ScoreAnchorSelectivity(List<string> conditions)
    {
        var score = 0;
        foreach (var c in conditions)
        {
            if (c.StartsWith("EXISTS (", StringComparison.Ordinal))
            {
                score += HasPropertyPredicate(c) ? 50 : 15;
            }
            else if (HasPropertyPredicate(c) || c.Contains(".id =", StringComparison.Ordinal))
            {
                score += 20;
            }
            else
            {
                score += 1;
            }
        }
        return score;
    }

    private static bool HasPropertyPredicate(string condition) =>
        condition.Contains("json_extract(", StringComparison.Ordinal) ||
        condition.Contains(".name", StringComparison.Ordinal) ||
        condition.Contains(".path", StringComparison.Ordinal) ||
        condition.Contains(".file_path", StringComparison.Ordinal);

    private static void CollectTopLevelConjuncts(Expression? expr, List<Expression> conjuncts)
    {
        if (expr == null) return;
        if (expr is BinaryExpression { Operator: BinaryOperator.And } bin)
        {
            CollectTopLevelConjuncts(bin.Left, conjuncts);
            CollectTopLevelConjuncts(bin.Right, conjuncts);
        }
        else
        {
            conjuncts.Add(expr);
        }
    }

    private bool CanPushDownToAnchor(Expression expr, string targetVar)
    {
        if (_outerNodes.Contains(targetVar) ||
            _withAliases.ContainsKey(targetVar) ||
            _unwindVariables.Contains(targetVar) ||
            _pathVariables.ContainsKey(targetVar) ||
            _declaredRels.Contains(targetVar) ||
            _nodePropertySource.ContainsKey(targetVar))
        {
            return false;
        }

        var refs = GetReferencedIdentifiers(expr);
        if (refs.Count != 1 || !refs.Contains(targetVar)) return false;
        return IsSimpleAnchorExpression(expr);
    }

    private static bool IsSimpleAnchorExpression(Expression expr)
    {
        return expr switch
        {
            IdentifierExpression or PropertyAccessExpression or StringLiteralExpression or
                NumberLiteralExpression or BooleanLiteralExpression or NullLiteralExpression or
                ParameterExpression => true,
            HasLabelExpression hl => IsSimpleAnchorExpression(hl.Expression),
            UnaryExpression u => IsSimpleAnchorExpression(u.Operand),
            BinaryExpression b => IsSimpleAnchorExpression(b.Left) && IsSimpleAnchorExpression(b.Right),
            ListExpression l => l.Items.All(IsSimpleAnchorExpression),
            FunctionCallExpression f => !HasAggregation(f) && f.Arguments.All(IsSimpleAnchorExpression),
            _ => false
        };
    }

    private static Expression RewriteVariable(Expression expr, string fromVar, string toVar)
    {
        return expr switch
        {
            IdentifierExpression id when id.Name.Equals(fromVar, StringComparison.OrdinalIgnoreCase) =>
                new IdentifierExpression(toVar),
            PropertyAccessExpression prop when prop.Variable.Equals(fromVar, StringComparison.OrdinalIgnoreCase) =>
                new PropertyAccessExpression(toVar, prop.PropertyName),
            HasLabelExpression hl =>
                new HasLabelExpression(RewriteVariable(hl.Expression, fromVar, toVar), hl.Label),
            BinaryExpression bin =>
                new BinaryExpression(RewriteVariable(bin.Left, fromVar, toVar), bin.Operator, RewriteVariable(bin.Right, fromVar, toVar)),
            UnaryExpression un =>
                new UnaryExpression(un.Operator, RewriteVariable(un.Operand, fromVar, toVar)),
            FunctionCallExpression fn =>
                new FunctionCallExpression(fn.FunctionName, fn.IsDistinct, fn.Arguments.Select(a => RewriteVariable(a, fromVar, toVar)).ToList()),
            ListExpression list =>
                new ListExpression(list.Items.Select(i => RewriteVariable(i, fromVar, toVar)).ToList()),
            _ => expr
        };
    }

    private void DispatchVarLenHop(
        RelationshipPattern rel,
        string cteName,
        string relVar,
        NodePattern prevNode,
        string prevVar,
        NodePattern targetNode,
        string targetVar,
        bool prevDeclared,
        bool targetDeclared,
        bool isOptional,
        string joinKeyword,
        StringBuilder fromAndJoins,
        List<OptionalWhereConjunct> optionalWhereExtra,
        List<string> relOnConditions,
        List<string> nodeOnConditions)
    {
        var forceCrossJoin = !isOptional && (prevDeclared || targetDeclared);
        if (prevDeclared && !targetDeclared)
        {
            ProcessVarLenForwardHop(rel, cteName, relVar, prevVar, targetNode, targetVar, isOptional, joinKeyword, fromAndJoins, optionalWhereExtra, relOnConditions, nodeOnConditions, forceCrossJoin);
        }
        else if (!prevDeclared && targetDeclared)
        {
            ProcessVarLenBackwardHop(rel, cteName, relVar, prevNode, prevVar, targetVar, isOptional, joinKeyword, fromAndJoins, optionalWhereExtra, relOnConditions, nodeOnConditions, forceCrossJoin);
        }
        else if (prevDeclared && targetDeclared)
        {
            ProcessVarLenConnectingHop(rel, cteName, relVar, prevVar, targetVar, isOptional, joinKeyword, fromAndJoins, optionalWhereExtra, relOnConditions);
        }
    }

    private void BuildVarLenRecursiveCte(
        string cteName,
        RelationshipPattern rel,
        int minDepth,
        int? maxDepth,
        List<string> startFilterConditions,
        List<string> endFilterConditions,
        bool needsPathNodes = false,
        bool startDeclared = false,
        bool endDeclared = false)
    {
        var edgeKindPred = "1=1";
        if (rel.RelationshipKinds.Count == 1)
        {
            var kind = rel.RelationshipKinds[0];
            var typeName = kind != RelationshipKind.Unspecified ? kind.ToCypherType() : rel.Types[0];
            edgeKindPred = $"e.kind = {GraphKindCodec.EncodeRelKind(typeName)}";
        }
        else if (rel.RelationshipKinds.Count > 1)
        {
            var kinds = string.Join(", ", rel.RelationshipKinds.Select((k, idx) =>
                GraphKindCodec.EncodeRelKind(k != RelationshipKind.Unspecified ? k.ToCypherType() : rel.Types[idx])));
            edgeKindPred = $"e.kind IN ({kinds})";
        }

        var isUndirected = rel.Direction == Direction.Undirected;
        var startScore = ScoreAnchorSelectivity(startFilterConditions);
        var endScore = ScoreAnchorSelectivity(endFilterConditions);

        // When start node is already bound in outer scope (startDeclared) and end is unbound,
        // prefer forward traversal unless end has a highly selective property match (score >= 20) and start has none.
        var walkBackwardsFromEnd = !isUndirected && !needsPathNodes &&
            (startDeclared && !endDeclared
                ? endScore >= 20 && startScore == 0
                : (!startDeclared && endDeclared ? startScore < 20 || endScore >= startScore : endScore > startScore));
        var activeAnchorFilters = walkBackwardsFromEnd ? endFilterConditions : startFilterConditions;

        var edgeSourceTable = isUndirected
            ? $"(SELECT from_id, to_id FROM edges e WHERE {edgeKindPred} UNION ALL SELECT to_id AS from_id, from_id AS to_id FROM edges e WHERE {edgeKindPred} AND from_id != to_id) e"
            : "edges e";
        var edgeWherePred = isUndirected ? "1=1" : edgeKindPred;

        var anchorSb = new StringBuilder();
        var cols = needsPathNodes
            ? "start_id, end_id, depth, path_visited, path_nodes"
            : "start_id, end_id, depth, path_visited";
        var zeroNodes = needsPathNodes ? ", json_array(nid) AS path_nodes" : "";
        var anchorNodes = needsPathNodes ? ", json_array(e.from_id, e.to_id) AS path_nodes" : "";
        var recNodes = needsPathNodes ? ", json_insert(c.path_nodes, '$[#]', e.to_id)" : "";

        if (minDepth == 0)
        {
            if (activeAnchorFilters.Count > 0)
            {
                anchorSb.AppendLine($"    SELECT nid AS start_id, nid AS end_id, 0 AS depth, '/' || nid || '/' AS path_visited{zeroNodes} FROM nodes _src_anc WHERE {string.Join(" AND ", activeAnchorFilters)}");
            }
            else
            {
                anchorSb.AppendLine($"    SELECT nid AS start_id, nid AS end_id, 0 AS depth, '/' || nid || '/' AS path_visited{zeroNodes} FROM nodes");
            }
            anchorSb.AppendLine("    UNION ALL");
        }

        if (walkBackwardsFromEnd)
        {
            var whereClause = activeAnchorFilters.Count > 0
                ? $"WHERE {string.Join(" AND ", activeAnchorFilters)} AND {edgeWherePred}"
                : $"WHERE {edgeWherePred}";
            anchorSb.Append($"    SELECT e.from_id AS start_id, e.to_id AS end_id, 1 AS depth, '/' || e.from_id || '/' || e.to_id || '/' AS path_visited FROM nodes _src_anc CROSS JOIN {edgeSourceTable} ON e.to_id = _src_anc.nid {whereClause}");

            var maxDepthCond = maxDepth.HasValue ? $" AND c.depth < {maxDepth.Value}" : "";
            var recursiveSql = $@"    SELECT e.from_id, c.end_id, c.depth + 1, '/' || e.from_id || c.path_visited
    FROM {cteName} c
    CROSS JOIN {edgeSourceTable} ON e.to_id = c.start_id
    WHERE {edgeWherePred}{maxDepthCond} AND instr(c.path_visited, '/' || e.from_id || '/') = 0";

            if (_maxPathTraversals.HasValue && _maxPathTraversals.Value > 0)
            {
                var rawName = $"{cteName}_raw";
                var rawRecSql = recursiveSql.Replace($"FROM {cteName} c", $"FROM {rawName} c");
                _ctes.Add($"{rawName}({cols}) AS (\n{anchorSb}\n    UNION ALL\n{rawRecSql}\n)");
                _ctes.Add($"{cteName}({cols}) AS (\n    SELECT * FROM {rawName} LIMIT {_maxPathTraversals.Value}\n)");
            }
            else
            {
                var cteSql = $"{cteName}({cols}) AS (\n{anchorSb}\n    UNION ALL\n{recursiveSql}\n)";
                _ctes.Add(cteSql);
            }
            return;
        }

        if (activeAnchorFilters.Count > 0)
        {
            var wherePart = isUndirected
                ? string.Join(" AND ", activeAnchorFilters)
                : $"{string.Join(" AND ", activeAnchorFilters)} AND {edgeWherePred}";
            anchorSb.Append($"    SELECT e.from_id AS start_id, e.to_id AS end_id, 1 AS depth, '/' || e.from_id || '/' || e.to_id || '/' AS path_visited{anchorNodes} FROM nodes _src_anc CROSS JOIN {edgeSourceTable} ON e.from_id = _src_anc.nid WHERE {wherePart}");
        }
        else
        {
            var wherePart = isUndirected ? "" : $" WHERE {edgeWherePred}";
            anchorSb.Append($"    SELECT e.from_id AS start_id, e.to_id AS end_id, 1 AS depth, '/' || e.from_id || '/' || e.to_id || '/' AS path_visited{anchorNodes} FROM {edgeSourceTable}{wherePart}");
        }

        var fwdMaxDepthCond = maxDepth.HasValue ? $" AND c.depth < {maxDepth.Value}" : "";
        var fwdWherePrefix = isUndirected ? "" : $"{edgeWherePred} AND ";
        var fwdRecursiveSql = $@"    SELECT c.start_id, e.to_id, c.depth + 1, c.path_visited || e.to_id || '/'{recNodes}
    FROM {cteName} c
    CROSS JOIN {edgeSourceTable} ON e.from_id = c.end_id
    WHERE {fwdWherePrefix}instr(c.path_visited, '/' || e.to_id || '/') = 0{fwdMaxDepthCond}";

        if (_maxPathTraversals.HasValue && _maxPathTraversals.Value > 0)
        {
            var rawName = $"{cteName}_raw";
            var rawFwdSql = fwdRecursiveSql.Replace($"FROM {cteName} c", $"FROM {rawName} c");
            _ctes.Add($"{rawName}({cols}) AS (\n{anchorSb}\n    UNION ALL\n{rawFwdSql}\n)");
            _ctes.Add($"{cteName}({cols}) AS (\n    SELECT * FROM {rawName} LIMIT {_maxPathTraversals.Value}\n)");
        }
        else
        {
            var fwdCteSql = $"{cteName}({cols}) AS (\n{anchorSb}\n    UNION ALL\n{fwdRecursiveSql}\n)";
            _ctes.Add(fwdCteSql);
        }
    }

    private List<string> BuildVarLenRelConditions(
        string cteName,
        string relVar,
        string prevVar,
        string targetVar,
        int minDepth,
        int? maxDepth,
        bool isShortestPath)
    {
        var rVar = EscapeVar(relVar);
        var pVar = EscapeVar(prevVar);
        var tVar = EscapeVar(targetVar);

        var conditions = new List<string> { $"{rVar}.depth >= {minDepth}" };
        if (maxDepth.HasValue)
        {
            conditions.Add($"{rVar}.depth <= {maxDepth.Value}");
        }

        if (isShortestPath)
        {
            conditions.Add($"{rVar}.depth = (SELECT min(depth) FROM {cteName} WHERE start_id = {pVar}.nid AND end_id = {tVar}.nid)");
        }

        return conditions;
    }

    private void ProcessVarLenForwardHop(
        RelationshipPattern rel,
        string cteName,
        string relVar,
        string prevVar,
        NodePattern targetNode,
        string targetVar,
        bool isOptional,
        string joinKeyword,
        StringBuilder fromAndJoins,
        List<OptionalWhereConjunct> optionalWhereExtra,
        List<string> relOnConditions,
        List<string> nodeOnConditions,
        bool forceCrossJoin = false)
    {
        var pRowId = GetNodeRowIdSql(prevVar);
        var tVar = EscapeVar(targetVar);
        var rVar = EscapeVar(relVar);

        AddVarLenHopEndpoints(rel.Direction, isForward: true, rVar, pRowId, $"{tVar}.nid", relOnConditions, nodeOnConditions);
        FinishVarLenHop(cteName, relVar, rVar, targetVar, targetNode, isOptional, joinKeyword, fromAndJoins, optionalWhereExtra, relOnConditions, nodeOnConditions, forceCrossJoin);
    }

    private void ProcessVarLenBackwardHop(
        RelationshipPattern rel,
        string cteName,
        string relVar,
        NodePattern prevNode,
        string prevVar,
        string targetVar,
        bool isOptional,
        string joinKeyword,
        StringBuilder fromAndJoins,
        List<OptionalWhereConjunct> optionalWhereExtra,
        List<string> relOnConditions,
        List<string> nodeOnConditions,
        bool forceCrossJoin = false)
    {
        var pVar = EscapeVar(prevVar);
        var tRowId = GetNodeRowIdSql(targetVar);
        var rVar = EscapeVar(relVar);

        AddVarLenHopEndpoints(rel.Direction, isForward: false, rVar, $"{pVar}.nid", tRowId, relOnConditions, nodeOnConditions);
        FinishVarLenHop(cteName, relVar, rVar, prevVar, prevNode, isOptional, joinKeyword, fromAndJoins, optionalWhereExtra, relOnConditions, nodeOnConditions, forceCrossJoin);
    }

    private static void AddVarLenHopEndpoints(
        Direction direction,
        bool isForward,
        string rVar,
        string pRowId,
        string tRowId,
        List<string> relOnConditions,
        List<string> nodeOnConditions)
    {
        var fixedRowId = isForward ? pRowId : tRowId;
        var freeRowId = isForward ? tRowId : pRowId;
        var useStartForFixed = isForward ? direction != Direction.Incoming : direction == Direction.Incoming;

        if (useStartForFixed)
        {
            relOnConditions.Add($"{rVar}.start_id = {fixedRowId}");
            nodeOnConditions.Add($"{freeRowId} = {rVar}.end_id");
        }
        else
        {
            relOnConditions.Add($"{rVar}.end_id = {fixedRowId}");
            nodeOnConditions.Add($"{freeRowId} = {rVar}.start_id");
        }
    }

    private void FinishVarLenHop(
        string cteName,
        string relVar,
        string rVar,
        string boundVar,
        NodePattern boundNode,
        bool isOptional,
        string joinKeyword,
        StringBuilder fromAndJoins,
        List<OptionalWhereConjunct> optionalWhereExtra,
        List<string> relOnConditions,
        List<string> nodeOnConditions,
        bool forceCrossJoin = false)
    {
        _declaredRels.Add(relVar);
        _varLenRels.Add(relVar);
        _declaredNodes.Add(boundVar);

        AddNodeFiltersToConditions(boundNode, boundVar, nodeOnConditions);
        ApplyOptionalWhereExtra(isOptional, optionalWhereExtra, nodeOnConditions);
        EmitVarLenRelAndNodeJoin(cteName, rVar, EscapeVar(boundVar), relOnConditions, nodeOnConditions, joinKeyword, fromAndJoins, forceCrossJoin);
    }

    private void ProcessVarLenConnectingHop(
        RelationshipPattern rel,
        string cteName,
        string relVar,
        string prevVar,
        string targetVar,
        bool isOptional,
        string joinKeyword,
        StringBuilder fromAndJoins,
        List<OptionalWhereConjunct> optionalWhereExtra,
        List<string> relOnConditions)
    {
        var pRowId = GetNodeRowIdSql(prevVar);
        var tRowId = GetNodeRowIdSql(targetVar);
        var rVar = EscapeVar(relVar);

        if (rel.Direction == Direction.Incoming)
        {
            relOnConditions.Add($"{rVar}.end_id = {pRowId} AND {rVar}.start_id = {tRowId}");
        }
        else
        {
            relOnConditions.Add($"{rVar}.start_id = {pRowId} AND {rVar}.end_id = {tRowId}");
        }

        _declaredRels.Add(relVar);
        _varLenRels.Add(relVar);
        ApplyOptionalWhereExtra(isOptional, optionalWhereExtra, relOnConditions);

        fromAndJoins.AppendLine();
        fromAndJoins.Append($"{joinKeyword} {cteName} {rVar} ON {string.Join(" AND ", relOnConditions)}");
    }

    private static void EmitVarLenRelAndNodeJoin(
        string cteName,
        string rVar,
        string nodeVar,
        List<string> relOnConditions,
        List<string> nodeOnConditions,
        string joinKeyword,
        StringBuilder fromAndJoins,
        bool forceCrossJoin = false)
    {
        var cteJoin = forceCrossJoin ? "CROSS JOIN" : joinKeyword;
        var nodeJoin = forceCrossJoin ? "CROSS JOIN" : joinKeyword;
        fromAndJoins.AppendLine();
        fromAndJoins.Append($"{cteJoin} {cteName} {rVar} ON {string.Join(" AND ", relOnConditions)}");
        fromAndJoins.AppendLine();
        fromAndJoins.Append($"{nodeJoin} nodes {nodeVar} ON {string.Join(" AND ", nodeOnConditions)}");
    }

    private (StringBuilder FromJoins, List<string> Conditions) BuildSubqueryPath(PathPattern path, string prefix)
    {
        List<string> conditions = [];
        var fromJoins = new StringBuilder();
        var localJoinedNodes = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        var headVar = path.Head.Variable;
        var headIsOuter = headVar != null && _declaredNodes.Contains(headVar);
        var rawHeadVar = headVar ?? $"{prefix}_h{_varIndex++}";
        var escHeadVar = EscapeVar(rawHeadVar);

        if (!headIsOuter)
        {
            localJoinedNodes.Add(rawHeadVar);
            fromJoins.Append($"nodes {escHeadVar}");
            AddNodeFiltersToConditions(path.Head, rawHeadVar, conditions);
        }
        else if (path.Head.Labels.Count > 0 || path.Head.Properties != null)
        {
            AddNodeFiltersToConditions(path.Head, rawHeadVar, conditions);
        }

        var prevRawVar = rawHeadVar;
        for (var i = 0; i < path.Chain.Count; i++)
        {
            var element = path.Chain[i];
            var rel = element.Relationship;
            var targetNode = element.Target;
            var rawRelVar = rel.Variable != null && !_declaredRels.Contains(rel.Variable)
                ? rel.Variable
                : $"{prefix}_r{_varIndex++}";
            var escRelVar = EscapeVar(rawRelVar);
            var targetVar = targetNode.Variable;
            var targetIsOuter = targetVar != null && _declaredNodes.Contains(targetVar);
            var rawTargetVar = targetVar ?? $"{prefix}_t{_varIndex++}";
            var escTargetVar = EscapeVar(rawTargetVar);

            if (!targetIsOuter && localJoinedNodes.Add(rawTargetVar))
            {
                fromJoins.Append(fromJoins.Length == 0
                    ? $"edges {escRelVar} JOIN nodes {escTargetVar}"
                    : $" JOIN edges {escRelVar} JOIN nodes {escTargetVar}");
                AddNodeFiltersToConditions(targetNode, rawTargetVar, conditions);
            }
            else
            {
                fromJoins.Append(fromJoins.Length == 0 ? $"edges {escRelVar}" : $" JOIN edges {escRelVar}");
                if (targetNode.Labels.Count > 0 || targetNode.Properties != null)
                {
                    AddNodeFiltersToConditions(targetNode, rawTargetVar, conditions);
                }
            }

            var prevIdSrc = _nodeRowIdSource.TryGetValue(prevRawVar, out var pSrc) ? pSrc : $"{EscapeVar(prevRawVar)}.nid";
            var targetIdSrc = _nodeRowIdSource.TryGetValue(rawTargetVar, out var tSrc) ? tSrc : $"{escTargetVar}.nid";

            switch (rel.Direction)
            {
                case Direction.Outgoing:
                    conditions.Add($"{escRelVar}.from_id = {prevIdSrc}");
                    conditions.Add($"{targetIdSrc} = {escRelVar}.to_id");
                    break;
                case Direction.Incoming:
                    conditions.Add($"{escRelVar}.to_id = {prevIdSrc}");
                    conditions.Add($"{targetIdSrc} = {escRelVar}.from_id");
                    break;
                case Direction.Undirected:
                    conditions.Add($"({escRelVar}.from_id = {prevIdSrc} OR {escRelVar}.to_id = {prevIdSrc})");
                    conditions.Add($"{targetIdSrc} = CASE WHEN {escRelVar}.from_id = {prevIdSrc} THEN {escRelVar}.to_id ELSE {escRelVar}.from_id END");
                    break;
            }

            AddRelKindConditions(rel, rawRelVar, conditions);
            prevRawVar = rawTargetVar;
        }

        return (fromJoins, conditions);
    }

    private string VisitPatternExpression(PatternExpression pat)
    {
        const string patternExprPrefix = "_pe";
        var (fromJoins, conditions) = BuildSubqueryPath(pat.Path, patternExprPrefix);
        var whereSql = conditions.Count > 0 ? string.Join(" AND ", conditions) : null;
        return SqlTemplates.RenderExistsSubquery(fromJoins.ToString(), whereSql);
    }

    private string VisitPatternComprehension(PatternComprehensionExpression patComp)
    {
        const string patternCompPrefix = "_pc";
        var (fromJoins, conditions) = BuildSubqueryPath(patComp.Path, patternCompPrefix);

        var addedNodes = new List<string>();
        var addedRels = new List<string>();

        if (patComp.Path.Head.Variable != null && _declaredNodes.Add(patComp.Path.Head.Variable))
        {
            addedNodes.Add(patComp.Path.Head.Variable);
        }
        foreach (var elem in patComp.Path.Chain)
        {
            if (elem.Relationship.Variable != null && _declaredRels.Add(elem.Relationship.Variable))
            {
                addedRels.Add(elem.Relationship.Variable);
            }
            if (elem.Target.Variable != null && _declaredNodes.Add(elem.Target.Variable))
            {
                addedNodes.Add(elem.Target.Variable);
            }
        }

        try
        {
            if (patComp.Filter != null)
            {
                conditions.Add(VisitExpression(patComp.Filter));
            }

            var projSql = VisitExpression(patComp.Projection);
            var whereSql = conditions.Count > 0 ? string.Join(" AND ", conditions) : null;
            return SqlTemplates.RenderCollectSubquery(false, projSql, fromJoins.ToString(), whereSql);
        }
        finally
        {
            foreach (var n in addedNodes) _declaredNodes.Remove(n);
            foreach (var r in addedRels) _declaredRels.Remove(r);
        }
    }
}
