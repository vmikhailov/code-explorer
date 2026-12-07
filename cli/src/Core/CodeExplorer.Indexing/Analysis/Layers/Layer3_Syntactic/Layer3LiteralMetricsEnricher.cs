using CodeExplorer.Core.Common.Nodes.Layer1_Physical;
using CodeExplorer.Core.Common.Nodes.Layer3_Syntactic;
using CodeExplorer.Core.Parser.Syntax;

namespace CodeExplorer.Core.Parser.Layers;

/// <summary>
/// Computes language-agnostic string literal density metrics (<c>string_literal_count</c> on
/// <see cref="FunctionNode"/> / <see cref="MemberNode"/> and <c>string_match_arms</c> on
/// <see cref="FunctionNode"/>) to support anti-hardcode architectural gates (<c>SIG-M-I-007</c>).
/// </summary>
internal static class Layer3LiteralMetricsEnricher
{
    internal static void EnrichMembersWithStringLiteralCounts(SyntaxNode root, FileNode fileNode)
    {
        var membersByKey = new Dictionary<(int Line, string Name), MemberNode>();
        CollectMemberNodes(fileNode, membersByKey);
        if (membersByKey.Count == 0) return;

        PopulateMemberStringLiteralCounts(root, membersByKey);
    }

    internal static int CountStringSwitchPatterns(ControlFlowStmtSyntax switchStmt)
    {
        var count = 0;
        for (var i = 0; i < switchStmt.Children.Count; i++)
        {
            if (switchStmt.Children[i] is SyntaxList { Kind: SyntaxListKind.SwitchArms } arms)
            {
                for (var j = 0; j < arms.Children.Count; j++)
                {
                    var arm = arms.Children[j];
                    if (arm is LiteralExprSyntax { LiteralKind: LiteralSyntaxKind.String or LiteralSyntaxKind.RawString })
                    {
                        count++;
                    }
                    else if (arm is ControlFlowStmtSyntax armCf && armCf.Condition != null)
                    {
                        count += CountStringLiterals(armCf.Condition);
                    }
                    else if (arm is not BlockStmtSyntax)
                    {
                        // Count string literals in case/pattern headers (excluding arm body blocks).
                        for (var k = 0; k < arm.Children.Count; k++)
                        {
                            if (arm.Children[k] is BlockStmtSyntax) break;
                            count += CountStringLiterals(arm.Children[k]);
                        }
                    }
                }
            }
        }
        return count;
    }

    internal static int CountStringLiterals(SyntaxNode? node)
    {
        if (node == null) return 0;
        var count = node is LiteralExprSyntax { LiteralKind: LiteralSyntaxKind.String or LiteralSyntaxKind.RawString } ? 1 : 0;
        for (var i = 0; i < node.Children.Count; i++)
        {
            var child = node.Children[i];
            if (child is FunctionDeclSyntax or TypeDeclSyntax) continue;
            count += CountStringLiterals(child);
        }
        return count;
    }

    private static void CollectMemberNodes(IOntologyNode container, Dictionary<(int Line, string Name), MemberNode> map)
    {
        for (var i = 0; i < container.Children.Count; i++)
        {
            var child = container.Children[i];
            if (child is MemberNode mem)
            {
                map.TryAdd((mem.StartLine, mem.Name), mem);
            }
            else if (child is TypeNode or FunctionNode)
            {
                CollectMemberNodes(child, map);
            }
        }
    }

    private static void PopulateMemberStringLiteralCounts(SyntaxNode node, Dictionary<(int Line, string Name), MemberNode> map)
    {
        if (node is MemberDeclSyntax or VariableDeclSyntax)
        {
            var decl = (DeclarationSyntax)node;
            var name = decl.Name;
            if (!string.IsNullOrEmpty(name) &&
                map.TryGetValue((node.Span.StartLine + 1, name), out var mem) &&
                mem.StringLiteralCount is null)
            {
                var count = CountStringLiterals(node);
                if (count > 0)
                {
                    mem.StringLiteralCount = count;
                }
            }
        }

        for (var i = 0; i < node.Children.Count; i++)
        {
            PopulateMemberStringLiteralCounts(node.Children[i], map);
        }
    }
}
