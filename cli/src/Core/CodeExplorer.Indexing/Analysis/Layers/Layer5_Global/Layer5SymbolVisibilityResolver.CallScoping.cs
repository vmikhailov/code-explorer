namespace CodeExplorer.Core.Parser.Layers;

internal static partial class Layer5SymbolVisibilityResolver
{
    private const int FamilyUnknown = 0;
    private const int FamilyJsTs = 1;
    private const int FamilyPython = 2;
    private const int FamilyGo = 3;
    private const int FamilyDotNet = 4;
    private const int FamilyJvm = 5;
    private const int FamilyRust = 6;
    private const int FamilyPhp = 7;
    private const int FamilyPerl = 8;
    private const int FamilyRuby = 9;
    private const int FamilyNativeC = 10;
    private const int FamilyColdFusion = 11;
    private const string TypeIdSegment = ":Type:";
    private const string DotWildcardSuffix = ".*";
    private const string PythonInitMethodName = "__init__";
    private const string ClassLabel = "Class";

    internal static string? TryResolveSameFilePythonClass(
        string normCallerFile,
        string targetName,
        Layer5Context ctx)
    {
        if (!normCallerFile.EndsWith(".py", StringComparison.OrdinalIgnoreCase))
        {
            return null;
        }

        if (ctx.FileScopedSymbols.TryGetValue((normCallerFile, OntologyConstants.NodeLabels.Type, targetName), out var typeId) ||
            ctx.FileScopedSymbols.TryGetValue((normCallerFile, ClassLabel, targetName), out typeId))
        {
            return typeId;
        }

        return null;
    }

    internal static void TryAppendPythonInitCall(
        Reference refItem,
        string? targetNodeId,
        Layer5AnalysisParser.SymbolLookups symbols,
        Layer5Context ctx,
        List<Relationship> referenceRelationships)
    {
        if (string.IsNullOrEmpty(targetNodeId) ||
            !targetNodeId.Contains(TypeIdSegment, StringComparison.Ordinal))
        {
            return;
        }

        var typeFile = Layer5AnalysisParser.ExtractFilePathFromSymbolId(targetNodeId);
        var typeName = Layer5AnalysisParser.ExtractSymbolNameFromId(targetNodeId);
        if (string.IsNullOrEmpty(typeFile) ||
            string.IsNullOrEmpty(typeName) ||
            !typeFile.EndsWith(".py", StringComparison.OrdinalIgnoreCase))
        {
            return;
        }

        var normTypeFile = NormalizeWorkspaceRelativeFilePath(typeFile, ctx) ?? typeFile;
        string? initId = null;
        if (!symbols.FunctionSymbolsByFile.TryGetValue((normTypeFile, $"{typeName}.{PythonInitMethodName}"), out initId) &&
            symbols.SymbolsByFile.TryGetValue(normTypeFile, out var symsInFile))
        {
            for (var i = 0; i < symsInFile.Count; i++)
            {
                var (_, fnName, symId) = symsInFile[i];
                if (!string.Equals(fnName, PythonInitMethodName, StringComparison.Ordinal)) continue;
                var fnScope = GetOrInferSymbolScope(symId, normTypeFile, ctx);
                if (string.Equals(fnScope.EnclosingTypeName, typeName, StringComparison.Ordinal))
                {
                    initId = symId;
                    break;
                }
            }
        }

        if (!string.IsNullOrEmpty(initId) && initId != refItem.ScopeSymbolId)
        {
            referenceRelationships.Add(Relationship.CreateWithCallSite(
                refItem.ScopeSymbolId,
                initId,
                RelationshipKind.Calls,
                refItem.Line,
                refItem.Column,
                refItem.Context,
                refItem.ArgFlow));
        }
    }

    internal static bool IsCallLanguageAndOwnerCompatible(
        string targetSymbolId,
        in SymbolScopeInfo callerScope,
        in SymbolScopeInfo targetScope,
        bool sameFile,
        bool hasExplicitReceiver,
        Layer5AnalysisParser.SymbolLookups symbols,
        Layer5Context ctx)
    {
        var callerFamily = ClassifyRuntimeLanguageFamily(callerScope.FilePath);
        var targetFamily = ClassifyRuntimeLanguageFamily(targetScope.FilePath);
        if (callerFamily != FamilyUnknown && targetFamily != FamilyUnknown && callerFamily != targetFamily)
        {
            return false;
        }

        if (!hasExplicitReceiver &&
            !string.IsNullOrEmpty(targetScope.EnclosingTypeName) &&
            !targetSymbolId.Contains(TypeIdSegment, StringComparison.Ordinal))
        {
            return CanUnqualifiedCallReachEnclosingType(
                callerScope,
                targetScope.EnclosingTypeName,
                sameFile,
                callerFamily,
                symbols,
                ctx);
        }

        return true;
    }

    private static bool CanUnqualifiedCallReachEnclosingType(
        in SymbolScopeInfo callerScope,
        string targetEnclosingType,
        bool sameFile,
        int callerFamily,
        Layer5AnalysisParser.SymbolLookups symbols,
        Layer5Context ctx)
    {
        if (!string.IsNullOrEmpty(callerScope.EnclosingTypeName))
        {
            if (string.Equals(callerScope.EnclosingTypeName, targetEnclosingType, StringComparison.Ordinal) ||
                DoesTypeInheritFrom(callerScope.EnclosingTypeName, targetEnclosingType, symbols))
            {
                return true;
            }

            if (sameFile && (callerFamily == FamilyDotNet || callerFamily == FamilyJvm))
            {
                return true;
            }
        }

        if (callerFamily is FamilyDotNet or FamilyJvm)
        {
            return true;
        }

        if (!string.IsNullOrEmpty(callerScope.FilePath) &&
            ctx.FileImportedNamespaces.TryGetValue(callerScope.FilePath, out var importedNamespaces))
        {
            foreach (var ns in importedNamespaces)
            {
                var trimmed = ns.EndsWith(DotWildcardSuffix, StringComparison.Ordinal)
                    ? ns[..^2]
                    : ns;
                if (string.Equals(trimmed, targetEnclosingType, StringComparison.Ordinal) ||
                    (trimmed.Length > targetEnclosingType.Length &&
                     trimmed.EndsWith(targetEnclosingType, StringComparison.Ordinal) &&
                     trimmed[^(targetEnclosingType.Length + 1)] == '.'))
                {
                    return true;
                }
            }
        }

        return false;
    }

    internal static int ClassifyRuntimeLanguageFamily(string? filePath)
    {
        if (string.IsNullOrEmpty(filePath)) return FamilyUnknown;
        var ext = Path.GetExtension(filePath.AsSpan());
        if (ext.IsEmpty) return FamilyUnknown;

        if (ext.Equals(".ts", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".tsx", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".mts", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".cts", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".js", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".jsx", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".mjs", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".cjs", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".vue", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".svelte", StringComparison.OrdinalIgnoreCase))
        {
            return FamilyJsTs;
        }

        if (ext.Equals(".py", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".pyi", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".pyx", StringComparison.OrdinalIgnoreCase))
        {
            return FamilyPython;
        }

        if (ext.Equals(".go", StringComparison.OrdinalIgnoreCase))
        {
            return FamilyGo;
        }

        if (ext.Equals(".cs", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".fs", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".vb", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".razor", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".cshtml", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".xaml", StringComparison.OrdinalIgnoreCase))
        {
            return FamilyDotNet;
        }

        if (ext.Equals(".java", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".kt", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".kts", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".groovy", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".scala", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".xhtml", StringComparison.OrdinalIgnoreCase))
        {
            return FamilyJvm;
        }

        if (ext.Equals(".rs", StringComparison.OrdinalIgnoreCase)) return FamilyRust;

        if (ext.Equals(".php", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".phtml", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".inc", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".tpl", StringComparison.OrdinalIgnoreCase))
        {
            return FamilyPhp;
        }

        if (ext.Equals(".pl", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".pm", StringComparison.OrdinalIgnoreCase))
        {
            return FamilyPerl;
        }

        if (ext.Equals(".rb", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".erb", StringComparison.OrdinalIgnoreCase))
        {
            return FamilyRuby;
        }

        if (ext.Equals(".c", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".cc", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".cpp", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".cxx", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".h", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".hh", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".hpp", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".hxx", StringComparison.OrdinalIgnoreCase))
        {
            return FamilyNativeC;
        }

        if (ext.Equals(".cfm", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".cfc", StringComparison.OrdinalIgnoreCase) ||
            ext.Equals(".cfml", StringComparison.OrdinalIgnoreCase))
        {
            return FamilyColdFusion;
        }

        return FamilyUnknown;
    }
}
