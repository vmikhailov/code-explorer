using System.Text;
using CodeExplorer.Core.Parser.Syntax;
using Node = CodeExplorer.Core.Parser.Syntax.SyntaxNode;

namespace CodeExplorer.Parsers.Python;

internal static class PythonImportAndBindingHelper
{
    private const string FromPrefix = "from ";
    private const string ImportPrefix = "import ";
    private const string ImportKeywordToken = " import ";
    private const string AsKeywordToken = " as ";
    private const string WildcardSymbol = "*";

    private static readonly HashSet<string> BuiltInOrStdlibTypes = new(StringComparer.Ordinal)
    {
        "Path", "PurePath", "PosixPath", "WindowsPath",
        "Dict", "List", "Set", "Tuple", "FrozenSet", "Optional", "Union", "Any", "Callable",
        "Exception", "BaseException", "ValueError", "TypeError", "RuntimeError", "KeyError",
        "IndexError", "AttributeError", "OSError", "IOError", "FileNotFoundError",
        "Decimal", "UUID", "Enum", "IntEnum", "StrEnum", " Dataclass"
    };

    public static List<RawImport> ExtractRawImports(Node importNode)
    {
        var results = new List<RawImport>(1);
        var cleaned = NormalizeImportStatementText(importNode.Text);
        if (string.IsNullOrWhiteSpace(cleaned))
        {
            return results;
        }

        if (cleaned.StartsWith(FromPrefix, StringComparison.Ordinal))
        {
            ParseFromImport(cleaned, results);
            return results;
        }

        if (cleaned.StartsWith(ImportPrefix, StringComparison.Ordinal))
        {
            ParseDirectImport(cleaned[ImportPrefix.Length..], results);
        }

        return results;
    }

    public static string? TryExtractPythonAssignedClassName(Node assignmentNode, Node? rightNode)
    {
        var typeField = assignmentNode.GetChildForField(SyntaxFields.Type);
        if (typeField.IsValid())
        {
            var annotated = UnwrapPythonTypeAnnotation(typeField.Text);
            if (IsCandidateWorkspaceClassName(annotated))
            {
                return annotated;
            }
        }

        var expr = rightNode;
        if (expr is UnaryExprSyntax { IsAwait: true, Operand: not null } awaitExpr)
        {
            expr = awaitExpr.Operand;
        }

        if (expr is not CallExprSyntax callExpr)
        {
            return null;
        }

        string? calleeName = null;
        if (callExpr.Callee is IdentifierExprSyntax idCallee)
        {
            calleeName = idCallee.Name;
        }
        else if (callExpr.Callee is MemberAccessExprSyntax memCallee)
        {
            calleeName = memCallee.MemberName;
        }
        else if (!string.IsNullOrEmpty(callExpr.MethodName))
        {
            calleeName = callExpr.MethodName;
        }

        return IsCandidateWorkspaceClassName(calleeName) ? calleeName : null;
    }

    private static bool IsCandidateWorkspaceClassName(string? name)
    {
        if (string.IsNullOrWhiteSpace(name) || name.Length < 2)
        {
            return false;
        }

        if (!char.IsAsciiLetterUpper(name[0]) || BuiltInOrStdlibTypes.Contains(name))
        {
            return false;
        }

        for (var i = 1; i < name.Length; i++)
        {
            if (char.IsAsciiLetterLower(name[i]))
            {
                return true;
            }
        }

        return false;
    }

    private static string? UnwrapPythonTypeAnnotation(string rawType)
    {
        if (string.IsNullOrWhiteSpace(rawType)) return null;
        var text = rawType.Trim();

        var pipeIdx = text.IndexOf('|');
        if (pipeIdx > 0)
        {
            text = text[..pipeIdx].Trim();
        }

        if ((text.StartsWith("Optional[", StringComparison.Ordinal) ||
             text.StartsWith("Final[", StringComparison.Ordinal) ||
             text.StartsWith("ClassVar[", StringComparison.Ordinal)) &&
            text.EndsWith(']'))
        {
            var openIdx = text.IndexOf('[');
            text = text[(openIdx + 1)..^1].Trim();
            var commaIdx = text.IndexOf(',');
            if (commaIdx > 0) text = text[..commaIdx].Trim();
        }

        var genericIdx = text.IndexOf('[');
        if (genericIdx > 0)
        {
            text = text[..genericIdx].Trim();
        }

        var lastDot = text.LastIndexOf('.');
        if (lastDot >= 0 && lastDot + 1 < text.Length)
        {
            text = text[(lastDot + 1)..].Trim();
        }

        return text;
    }

    private static string NormalizeImportStatementText(string rawText)
    {
        if (string.IsNullOrWhiteSpace(rawText)) return string.Empty;

        var sb = new StringBuilder(rawText.Length);
        foreach (var rawLine in rawText.AsSpan().EnumerateLines())
        {
            var line = rawLine;
            var hashIdx = line.IndexOf('#');
            if (hashIdx >= 0)
            {
                line = line[..hashIdx];
            }

            line = line.Trim();
            if (line.EndsWith("\\", StringComparison.Ordinal))
            {
                line = line[..^1].TrimEnd();
            }

            if (line.IsEmpty) continue;
            if (sb.Length > 0) sb.Append(' ');
            sb.Append(line);
        }

        return sb.ToString();
    }

    private static void ParseFromImport(string cleaned, List<RawImport> results)
    {
        var afterFrom = cleaned[FromPrefix.Length..].Trim();
        var importIdx = afterFrom.IndexOf(ImportKeywordToken, StringComparison.Ordinal);
        if (importIdx <= 0)
        {
            return;
        }

        var moduleSpec = afterFrom[..importIdx].Trim().Replace(" ", string.Empty);
        var itemsPart = afterFrom[(importIdx + ImportKeywordToken.Length)..].Trim();
        if (itemsPart.StartsWith('(') && itemsPart.EndsWith(')'))
        {
            itemsPart = itemsPart[1..^1].Trim();
        }

        if (string.IsNullOrEmpty(moduleSpec) || string.IsNullOrEmpty(itemsPart))
        {
            return;
        }

        var isPureDots = IsAllDots(moduleSpec);
        var specifiers = new List<ImportSpecifier>();

        foreach (var rawItem in itemsPart.Split(',', StringSplitOptions.RemoveEmptyEntries))
        {
            var item = rawItem.Trim().Trim('(', ')').Trim();
            if (string.IsNullOrEmpty(item)) continue;

            if (item == WildcardSymbol)
            {
                specifiers.Add(new ImportSpecifier(WildcardSymbol));
                continue;
            }

            var (importedName, localName) = SplitAlias(item);
            if (string.IsNullOrEmpty(importedName) || string.IsNullOrEmpty(localName)) continue;

            specifiers.Add(new ImportSpecifier(localName, importedName));

            // For `from . import graph_writer`, also register `.graph_writer` as a submodule namespace candidate
            if (isPureDots)
            {
                results.Add(new RawImport(
                    $"{moduleSpec}{importedName}",
                    string.Empty,
                    ImportType.Internal,
                    [new ImportSpecifier(localName, WildcardSymbol, IsNamespace: true)]));
            }
        }

        if (specifiers.Count > 0)
        {
            results.Add(new RawImport(moduleSpec, string.Empty, ImportType.External, specifiers));
        }
    }

    private static void ParseDirectImport(string itemsPart, List<RawImport> results)
    {
        foreach (var rawItem in itemsPart.Split(',', StringSplitOptions.RemoveEmptyEntries))
        {
            var item = rawItem.Trim();
            if (string.IsNullOrEmpty(item)) continue;

            var (modulePath, alias) = SplitAlias(item);
            if (string.IsNullOrEmpty(modulePath)) continue;

            var localName = !string.IsNullOrEmpty(alias) ? alias : modulePath;
            results.Add(new RawImport(
                modulePath,
                string.Empty,
                ImportType.External,
                [new ImportSpecifier(localName, WildcardSymbol, IsNamespace: true)]));
        }
    }

    private static (string Name, string LocalName) SplitAlias(string item)
    {
        var asIdx = item.IndexOf(AsKeywordToken, StringComparison.Ordinal);
        if (asIdx > 0)
        {
            var orig = item[..asIdx].Trim();
            var alias = item[(asIdx + AsKeywordToken.Length)..].Trim();
            return (orig, string.IsNullOrEmpty(alias) ? orig : alias);
        }

        return (item, item);
    }

    private static bool IsAllDots(string s)
    {
        for (var i = 0; i < s.Length; i++)
        {
            if (s[i] != '.') return false;
        }
        return s.Length > 0;
    }
}
