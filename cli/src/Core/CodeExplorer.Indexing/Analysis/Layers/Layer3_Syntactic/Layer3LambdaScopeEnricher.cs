using CodeExplorer.Core.Common.Nodes.Layer3_Syntactic;
using CodeExplorer.Core.Parser.Syntax;

namespace CodeExplorer.Core.Parser.Layers;

/// <summary>
/// Collects named <see cref="LambdaExprSyntax"/> declarations (e.g. <c>export const fn = async () =&gt; {}</c>)
/// so <see cref="Layer3ScopeTreeEnricher"/> can enrich their scopes and complexity metrics.
/// </summary>
internal static class Layer3LambdaScopeEnricher
{
    internal static List<(SyntaxNode Body, FunctionNode FnNode)> CollectUnenrichedNamedLambdas(
        SyntaxNode root,
        Dictionary<(int Line, string Name), FunctionNode> functionsByLineAndName,
        HashSet<FunctionNode> enriched)
    {
        var byLine = new Dictionary<int, FunctionNode?>();
        foreach (var (key, fn) in functionsByLineAndName)
        {
            if (enriched.Contains(fn)) continue;
            if (!byLine.TryAdd(key.Line, fn))
            {
                byLine[key.Line] = null;
            }
        }

        var matches = new List<(SyntaxNode Body, FunctionNode FnNode)>();
        var stack = new Stack<SyntaxNode>();
        stack.Push(root);

        while (stack.Count > 0)
        {
            var current = stack.Pop();
            if (current is LambdaExprSyntax lambda)
            {
                FunctionNode? fnNode = null;
                if (current.Parent is DeclarationSyntax parentDecl &&
                    !string.IsNullOrWhiteSpace(parentDecl.Name))
                {
                    var fnName = parentDecl.Name;
                    if (!functionsByLineAndName.TryGetValue((lambda.Span.StartLine + 1, fnName), out fnNode))
                    {
                        functionsByLineAndName.TryGetValue((parentDecl.Span.StartLine + 1, fnName), out fnNode);
                    }
                }

                if (fnNode == null &&
                    !TryGetUniqueLineMatch(byLine, lambda.Span.StartLine + 1, out fnNode) &&
                    lambda.Parent != null)
                {
                    TryGetUniqueLineMatch(byLine, lambda.Parent.Span.StartLine + 1, out fnNode);
                }

                if (fnNode != null && enriched.Add(fnNode))
                {
                    var bodyNode = (SyntaxNode?)lambda.Body ?? (SyntaxNode?)lambda.FirstChildOfType<BlockStmtSyntax>() ?? lambda;
                    matches.Add((bodyNode, fnNode));
                }
            }

            for (var i = current.Children.Count - 1; i >= 0; i--)
            {
                stack.Push(current.Children[i]);
            }
        }

        return matches;
    }

    private static bool TryGetUniqueLineMatch(
        Dictionary<int, FunctionNode?> byLine,
        int line,
        out FunctionNode? fnNode)
    {
        if (byLine.TryGetValue(line, out fnNode) && fnNode != null)
        {
            return true;
        }
        fnNode = null;
        return false;
    }
}
