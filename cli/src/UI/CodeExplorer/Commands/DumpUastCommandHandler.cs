using System.Buffers;
using System.Diagnostics;
using System.Text;
using System.Text.Json;
using CodeExplorer.Core.Parser.Syntax;
using CodeExplorer.Options;
using CodeExplorer.Parsers.CSharp;
using CodeExplorer.Parsers.Go;
using CodeExplorer.Parsers.Java;
using CodeExplorer.Parsers.Python;
using CodeExplorer.Parsers.Rust;
using CodeExplorer.Parsers.TypeScript;

namespace CodeExplorer.Commands;

public static class DumpUastCommandHandler
{
    private const int InitialJsonBufferBytes = 4096;

    public static Task<int> HandleAsync(DumpUastOptions opts)
    {
        var sw = Stopwatch.StartNew();
        if (!Directory.Exists(opts.Root))
        {
            Console.Error.WriteLine($"Root directory not found: {opts.Root}");
            return Task.FromResult(1);
        }
        if (!File.Exists(opts.Manifest))
        {
            Console.Error.WriteLine($"Manifest file not found: {opts.Manifest}");
            return Task.FromResult(1);
        }

        var relPaths = File.ReadAllLines(opts.Manifest)
            .Select(l => l.Trim())
            .Where(l => !string.IsNullOrEmpty(l) && !l.StartsWith('#'))
            .ToArray();

        var results = new string?[relPaths.Length];
        var parsedCount = 0;

        Parallel.For(0, relPaths.Length, i =>
        {
            var rel = relPaths[i].Replace('\\', '/');
            var resolved = ResolveConverter(rel);
            if (resolved == null) return;

            var fullPath = Path.Combine(opts.Root, rel);
            if (!File.Exists(fullPath)) return;

            string source;
            try
            {
                source = File.ReadAllText(fullPath, Encoding.UTF8);
            }
            catch (IOException)
            {
                return;
            }

            var (converter, tsLang, canonLang) = resolved.Value;
            var doc = converter.Parse(source, tsLang, fullPath, rel);
            results[i] = SerializeDocumentLine(rel, canonLang, doc);
            Interlocked.Increment(ref parsedCount);
        });

        var outDir = Path.GetDirectoryName(opts.Output);
        if (!string.IsNullOrEmpty(outDir))
        {
            Directory.CreateDirectory(outDir);
        }

        using var writer = new StreamWriter(opts.Output, append: false, new UTF8Encoding(encoderShouldEmitUTF8Identifier: false));
        for (var i = 0; i < results.Length; i++)
        {
            if (results[i] != null)
            {
                writer.WriteLine(results[i]);
            }
        }

        sw.Stop();
        Console.WriteLine($"Dumped {parsedCount}/{relPaths.Length} UAST documents to {opts.Output} in {sw.ElapsedMilliseconds}ms.");
        return Task.FromResult(0);
    }

    private static (TreeSitterSyntaxConverterBase Converter, string TsLang, string CanonLang)? ResolveConverter(string relPath)
    {
        var ext = Path.GetExtension(relPath).ToLowerInvariant();
        return ext switch
        {
            ".cs" => (CSharpSyntaxConverter.Instance, "c-sharp", "csharp"),
            ".ts" or ".mts" or ".cts" => (TypeScriptSyntaxConverter.Instance, "typescript", "typescript"),
            ".tsx" => (TypeScriptSyntaxConverter.Instance, "tsx", "tsx"),
            ".js" or ".jsx" or ".mjs" or ".cjs" => (TypeScriptSyntaxConverter.Instance, "javascript", "javascript"),
            ".go" => (GoSyntaxConverter.Instance, "go", "go"),
            ".py" => (PythonSyntaxConverter.Instance, "python", "python"),
            ".java" => (JavaSyntaxConverter.Instance, "java", "java"),
            ".rs" => (RustSyntaxConverter.Instance, "rust", "rust"),
            _ => null
        };
    }

    private const string PropFile = "file";
    private const string PropLang = "lang";
    private const string PropNodes = "nodes";
    private const string PropKind = "k";
    private const string PropSpan = "s";
    private const string PropSub = "sub";
    private const string PropName = "n";
    private const string PropModifiers = "m";
    private const string PropValue = "val";
    private const string PropChildren = "c";

    private const string KindNamespace = "Namespace";
    private const string KindImport = "Import";
    private const string KindTypeDecl = "TypeDecl";
    private const string KindFunctionDecl = "FunctionDecl";
    private const string KindMemberDecl = "MemberDecl";
    private const string KindVariableDecl = "VariableDecl";
    private const string KindParameter = "Parameter";
    private const string KindAnnotation = "Annotation";
    private const string KindControlFlow = "ControlFlow";
    private const string KindCatch = "Catch";
    private const string KindCall = "Call";
    private const string KindLiteral = "Literal";
    private const string KindLambda = "Lambda";
    private const string KindReturn = "Return";
    private const string SubConst = "Const";
    private const string SubAsync = "Async";

    private static string SerializeDocumentLine(string relPath, string lang, SyntaxDocument doc)
    {
        var buffer = new ArrayBufferWriter<byte>(InitialJsonBufferBytes);
        using var jw = new Utf8JsonWriter(buffer);

        jw.WriteStartObject();
        jw.WriteString(PropFile, relPath);
        jw.WriteString(PropLang, lang);
        jw.WritePropertyName(PropNodes);
        jw.WriteStartArray();
        WriteSemanticChildren(jw, doc.Children);
        jw.WriteEndArray();
        jw.WriteEndObject();
        jw.Flush();

        return Encoding.UTF8.GetString(buffer.WrittenSpan);
    }

    private static void WriteSemanticChildren(Utf8JsonWriter jw, IReadOnlyList<SyntaxNode> children)
    {
        for (var i = 0; i < children.Count; i++)
        {
            WriteSemanticNode(jw, children[i]);
        }
    }

    private static void WriteSemanticNode(Utf8JsonWriter jw, SyntaxNode node)
    {
        switch (node)
        {
            case NamespaceDeclSyntax ns:
                WriteNode(jw, KindNamespace, null, ns.Name, ns.Modifiers, null, ns.Span, ns.Children);
                break;
            case ImportDeclSyntax imp:
                WriteNode(jw, KindImport, null, imp.Alias, imp.Modifiers, imp.ModulePath, imp.Span, imp.Children);
                break;
            case TypeDeclSyntax ty:
                WriteNode(jw, KindTypeDecl, ty.Kind.ToString(), ty.Name, ty.Modifiers, null, ty.Span, ty.Children);
                break;
            case FunctionDeclSyntax fn:
                WriteNode(jw, KindFunctionDecl, fn.Kind.ToString(), fn.Name, fn.Modifiers, null, fn.Span, fn.Children);
                break;
            case MemberDeclSyntax mem:
                WriteNode(jw, KindMemberDecl, mem.Kind.ToString(), mem.Name, mem.Modifiers, null, mem.Span, mem.Children);
                break;
            case VariableDeclSyntax vd when vd.IsDeclarator || !string.IsNullOrEmpty(vd.Name):
                WriteNode(jw, KindVariableDecl, vd.IsConstant ? SubConst : null, vd.Name, vd.Modifiers, null, vd.Span, vd.Children);
                break;
            case ParameterDeclSyntax p:
                WriteNode(jw, KindParameter, null, p.Name, p.Modifiers, p.Type, p.Span, p.Children);
                break;
            case AnnotationSyntax ann:
                WriteNode(jw, KindAnnotation, null, ann.Name, SyntaxModifiers.None, null, ann.Span, ann.Children);
                break;
            case ControlFlowStmtSyntax cf:
                WriteNode(jw, KindControlFlow, cf.Kind.ToString(), null, SyntaxModifiers.None, null, cf.Span, cf.Children);
                break;
            case CatchClauseSyntax cc:
                WriteNode(jw, KindCatch, null, null, SyntaxModifiers.None, cc.ExceptionType?.Name, cc.Span, cc.Children);
                break;
            case CallExprSyntax call:
                WriteNode(jw, KindCall, call.CallKind.ToString(), call.MethodName, SyntaxModifiers.None, call.Receiver?.Text, call.Span, call.Children);
                break;
            case LiteralExprSyntax lit:
                WriteNode(jw, KindLiteral, lit.LiteralKind.ToString(), null, SyntaxModifiers.None, lit.ValueText, lit.Span, lit.Children);
                break;
            case LambdaExprSyntax lam:
                WriteNode(jw, KindLambda, lam.IsAsync ? SubAsync : null, null, SyntaxModifiers.None, null, lam.Span, lam.Children);
                break;
            case ReturnStmtSyntax ret:
                WriteNode(jw, KindReturn, null, null, SyntaxModifiers.None, null, ret.Span, ret.Children);
                break;
            default:
                // Transparent structural wrappers (Block, SyntaxList, Argument, Expression wrappers, etc.)
                WriteSemanticChildren(jw, node.Children);
                break;
        }
    }

    private static void WriteNode(
        Utf8JsonWriter jw,
        string kind,
        string? subKind,
        string? name,
        SyntaxModifiers modifiers,
        string? value,
        TextSpan span,
        IReadOnlyList<SyntaxNode> children)
    {
        jw.WriteStartObject();
        jw.WriteString(PropKind, kind);
        jw.WritePropertyName(PropSpan);
        jw.WriteStartArray();
        jw.WriteNumberValue(span.StartLine);
        jw.WriteNumberValue(span.StartColumn);
        jw.WriteNumberValue(span.EndLine);
        jw.WriteNumberValue(span.EndColumn);
        jw.WriteEndArray();

        if (!string.IsNullOrEmpty(subKind)) jw.WriteString(PropSub, subKind);
        if (!string.IsNullOrEmpty(name)) jw.WriteString(PropName, name);
        if (modifiers != SyntaxModifiers.None) jw.WriteString(PropModifiers, modifiers.ToString());
        if (!string.IsNullOrEmpty(value)) jw.WriteString(PropValue, value);

        if (children.Count > 0)
        {
            jw.WritePropertyName(PropChildren);
            jw.WriteStartArray();
            WriteSemanticChildren(jw, children);
            jw.WriteEndArray();
        }

        jw.WriteEndObject();
    }
}
