using Node = CodeExplorer.Core.Parser.Syntax.SyntaxNode;

namespace CodeExplorer.Parsers.Rust.Libraries;

/// <summary>
/// Semantic extension for the Axum web framework in Rust.
/// Detects declarative routing constructs such as Router::new().route("/path", get(handler).post(handler))
/// and nested route scopes via .nest("/prefix", router).
/// </summary>
public class AxumLibraryParser : DeclarativeSemanticExtension
{
    private const string DefaultMethodGet = "GET";
    private const string AnyMethodName = "any";
    private const string RouteMethodName = "route";
    private const string NestMethodName = "nest";
    private const string ColonStr = ":";
    private const string SpaceStr = " ";
    private const string DoubleColonStr = "::";

    private static readonly HashSet<string> AxumHttpMethods = new(StringComparer.OrdinalIgnoreCase)
    {
        "get", "post", "put", "delete", "patch", "head", "options", "trace", "any"
    };

    public AxumLibraryParser()
    {
        Id = "axum";
        Name = "Axum";
        Type = SemanticExtensionType.Framework;
        LibraryRole = LibraryRole.WebService;
        SupportedPatterns = ["axum*"];
        CustomAstRules =
        [
            new CustomAstRule
            {
                NodeTypes = System.Collections.Frozen.FrozenSet.ToFrozenSet([TreeSitterSyntax.Rust.CallExpression]),
                MapNodeType = (node, ctx) => IsAxumRoute(node, out _, out _, out _) ? OntologyConstants.NodeLabels.EntryPoint : null,
                ExtractIdentifier = (node, _, _, _) => IsAxumRoute(node, out var m, out var r, out _) ? $"{m}:{r}" : null,
                CollectReferences = CollectReferencesCore
            }
        ];
    }

    private static void CollectReferencesCore(Node node, string scopeSymbolId, List<Reference> references, SemanticParseContext ctx)
    {
        if (IsAxumRoute(node, out _, out var fullRoute, out var handlers) && handlers.Count > 0)
        {
            var (_, handlerName) = handlers[0];
            if (!string.IsNullOrEmpty(handlerName))
            {
                references.Add(new Reference(handlerName, fullRoute.Replace(ColonStr, SpaceStr), OntologyConstants.Relationships.Implements));
                references.Add(new Reference(scopeSymbolId, handlerName, OntologyConstants.Relationships.Triggers));
            }
        }
    }

    public static bool IsAxumRoute(
        Node node,
        out string primaryMethod,
        out string fullRoute,
        out List<(string Method, string HandlerName)> handlers)
    {
        primaryMethod = DefaultMethodGet;
        fullRoute = "/";
        handlers = [];

        if (!node.Is(TreeSitterSyntax.Rust.CallExpression))
        {
            return false;
        }

        if (!RustAstHelper.GetMethodCallInfo(node, out var receiver, out var methodName, out var args))
        {
            return false;
        }

        if (methodName != RouteMethodName || args.Count < 2)
        {
            return false;
        }

        var pathArg = args[0];
        var rawPath = RustAstHelper.ExtractStringLiteral(pathArg);
        if (string.IsNullOrEmpty(rawPath))
        {
            return false;
        }

        var nestPrefix = ExtractNestedPrefix(receiver);
        fullRoute = RustAstHelper.CombineRoutes(nestPrefix, rawPath);

        var handlerArg = args[1];
        ExtractMethodRouters(handlerArg, handlers, isTopLevel: true);
        handlers.Reverse();

        if (handlers.Count > 0)
        {
            primaryMethod = handlers[0].Method;
        }

        return true;
    }

    private static void ExtractMethodRouters(Node handlerArg, List<(string Method, string HandlerName)> handlers, bool isTopLevel)
    {
        var unwrapped = RustAstHelper.UnwrapCallExpression(handlerArg);
        if (!unwrapped.Is(TreeSitterSyntax.Rust.CallExpression))
        {
            if (isTopLevel)
            {
                var text = CleanHandlerName(unwrapped.Text);
                if (!string.IsNullOrEmpty(text))
                {
                    handlers.Add((DefaultMethodGet, text));
                }
            }
            return;
        }

        if (RustAstHelper.GetMethodCallInfo(unwrapped, out var receiver, out var method, out var args))
        {
            var shortMethod = CleanHandlerName(method ?? string.Empty);
            if (!string.IsNullOrEmpty(shortMethod) && AxumHttpMethods.Contains(shortMethod))
            {
                var upperMethod = shortMethod.Equals(AnyMethodName, StringComparison.OrdinalIgnoreCase)
                    ? DefaultMethodGet
                    : shortMethod.ToUpperInvariant();
                var handlerName = args.Count > 0 ? CleanHandlerName(args[0].Text) : string.Empty;
                handlers.Add((upperMethod, handlerName));
            }

            if (receiver != null && receiver.IsValid())
            {
                ExtractMethodRouters(receiver, handlers, isTopLevel: false);
            }
        }
    }

    private static string ExtractNestedPrefix(Node? receiver)
    {
        var current = receiver;
        while (current != null && current.IsValid())
        {
            if (RustAstHelper.GetMethodCallInfo(current, out var parentReceiver, out var parentMethod, out var parentArgs))
            {
                if (parentMethod == NestMethodName && parentArgs.Count > 0)
                {
                    var nestPrefix = RustAstHelper.ExtractStringLiteral(parentArgs[0]);
                    if (!string.IsNullOrEmpty(nestPrefix))
                    {
                        var grandPrefix = ExtractNestedPrefix(parentReceiver);
                        return RustAstHelper.CombineRoutes(grandPrefix, nestPrefix);
                    }
                }
                current = parentReceiver;
            }
            else
            {
                break;
            }
        }
        return string.Empty;
    }

    private static string CleanHandlerName(string raw)
    {
        if (string.IsNullOrEmpty(raw)) return string.Empty;
        var trimmed = raw.Trim();
        var doubleColon = trimmed.LastIndexOf(DoubleColonStr, StringComparison.Ordinal);
        if (doubleColon >= 0)
        {
            trimmed = trimmed[(doubleColon + 2)..];
        }
        return trimmed.Trim();
    }
}
