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

    [ThreadStatic]
    private static string? _currentLang;

    private static string SerializeDocumentLine(string relPath, string lang, SyntaxDocument doc)
    {
        _currentLang = lang;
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
            if (_currentLang == "rust" && children[i] is AnnotationSyntax ann)
            {
                var isInnerAttr = ann.Document != null && ann.Document.Slice(ann.Span).TrimStart().StartsWith("#![", StringComparison.Ordinal);
                if (!isInnerAttr)
                {
                    DeclarationSyntax? nextDecl = null;
                    for (var j = i + 1; j < children.Count; j++)
                    {
                        if (children[j] is AnnotationSyntax) continue;
                        if (children[j] is DeclarationSyntax d) nextDecl = d;
                        break;
                    }
                    if (nextDecl != null && nextDecl.Annotations.Contains(ann))
                    {
                        continue;
                    }
                }
            }
            WriteSemanticNode(jw, children[i]);
        }
    }

    private static IReadOnlyList<SyntaxNode> WithAttachedAnnotations(DeclarationSyntax decl, IReadOnlyList<SyntaxNode> existing)
    {
        if (decl.Annotations.Count == 0) return existing;
        var extra = new List<SyntaxNode>();
        foreach (var ann in decl.Annotations)
        {
            if (!existing.Contains(ann))
            {
                extra.Add(ann);
            }
        }
        if (extra.Count == 0) return existing;
        extra.AddRange(existing);
        return extra;
    }

    private static void WriteSemanticNode(Utf8JsonWriter jw, SyntaxNode node)
    {
        switch (node)
        {
            case NamespaceDeclSyntax ns:
                if (_currentLang == "rust" && ns.Document != null && ns.Document.Slice(ns.Span).TrimEnd().EndsWith(";", StringComparison.Ordinal))
                {
                    WriteNode(jw, KindImport, null, null, ns.Modifiers, ns.Name, ns.Span, Array.Empty<SyntaxNode>());
                    break;
                }
                WriteNode(jw, KindNamespace, null, ns.Name, ns.Modifiers, null, ns.Span, _currentLang == "rust" ? WithAttachedAnnotations(ns, ns.Children) : ns.Children);
                break;
            case ImportDeclSyntax imp:
                var impChildren = imp.Children;
                var srcField = imp.GetChildForField(SyntaxFields.Source) ?? imp.GetChildForField(SyntaxFields.Path);
                if (srcField != null && impChildren.Count > 0)
                {
                    var filtered = new List<SyntaxNode>(impChildren.Count);
                    for (var i = 0; i < impChildren.Count; i++)
                    {
                        if (!ReferenceEquals(impChildren[i], srcField))
                        {
                            filtered.Add(impChildren[i]);
                        }
                    }
                    impChildren = filtered;
                }
                WriteNode(jw, KindImport, null, imp.Alias, imp.Modifiers, imp.ModulePath, imp.Span, impChildren);
                break;
            case TypeDeclSyntax ty:
                WriteNode(jw, KindTypeDecl, ty.Kind.ToString(), ty.Name, ty.Modifiers, null, ty.Span, _currentLang == "rust" ? WithAttachedAnnotations(ty, ty.Children) : ty.Children);
                break;
            case FunctionDeclSyntax fn:
                var fnKids = fn.Children;
                var resultNode = fn.GetChildForField("result");
                if ((fn.Receiver != null && fn.Receiver.Name is not ("self" or "this" or "cls") && fn.Receiver.Parent is SyntaxNode) || resultNode != null)
                {
                    var recvParent = fn.Receiver?.Name is not ("self" or "this" or "cls") ? fn.Receiver?.Parent : null;
                    fnKids = fnKids.Where(c =>
                        (recvParent == null || (!ReferenceEquals(c, recvParent) && !ReferenceEquals(c, fn.Receiver))) &&
                        (resultNode == null || !ReferenceEquals(c, resultNode))
                    ).ToArray();
                }
                WriteNode(jw, KindFunctionDecl, fn.Kind.ToString(), fn.Name, fn.Modifiers, null, fn.Span, _currentLang == "rust" ? WithAttachedAnnotations(fn, fnKids) : fnKids);
                break;
            case MemberDeclSyntax mem:
                if (mem.Kind == MemberSyntaxKind.Field && IsInsideVariableDecl(mem))
                {
                    break;
                }
                if (mem.Kind == MemberSyntaxKind.Field)
                {
                    var fieldNames = mem.Children.OfType<IdentifierExprSyntax>().Where(id => id.Role == IdentifierRole.Member).ToList();
                    if (fieldNames.Count > 1)
                    {
                        foreach (var fnId in fieldNames)
                        {
                            var fName = fnId.Text;
                            var fMods = mem.Modifiers;
                            if (fMods.HasFlag(SyntaxModifiers.Public) || fMods.HasFlag(SyntaxModifiers.Internal))
                            {
                                fMods = (fMods & ~(SyntaxModifiers.Public | SyntaxModifiers.Internal)) |
                                    (!string.IsNullOrEmpty(fName) && char.IsUpper(fName[0]) ? SyntaxModifiers.Public : SyntaxModifiers.Internal);
                            }
                            WriteNode(jw, KindMemberDecl, mem.Kind.ToString(), fName, fMods, null, mem.Span, Array.Empty<SyntaxNode>());
                        }
                        break;
                    }
                }
                var memChildren = mem.Children;
                if (!string.IsNullOrEmpty(mem.Name) && memChildren.Any(c => c is VariableDeclSyntax vd && vd.IsDeclarator && vd.Name == mem.Name))
                {
                    var flattened = new List<SyntaxNode>(memChildren.Count);
                    foreach (var mc in memChildren)
                    {
                        if (mc is VariableDeclSyntax mvd && mvd.IsDeclarator && mvd.Name == mem.Name)
                            flattened.AddRange(mvd.Children);
                        else
                            flattened.Add(mc);
                    }
                    memChildren = flattened;
                }
                WriteNode(jw, KindMemberDecl, mem.Kind.ToString(), mem.Name, mem.Modifiers, null, mem.Span, _currentLang == "rust" ? WithAttachedAnnotations(mem, memChildren) : memChildren);
                break;
            case VariableDeclSyntax vd when vd.IsDeclarator && vd.GetChildForField(SyntaxFields.Value) is LambdaExprSyntax lamDecl && !string.IsNullOrEmpty(vd.Name) && !vd.Name.StartsWith('{') && !vd.Name.StartsWith('['):
                var fnMods = vd.Modifiers | (lamDecl.IsAsync ? SyntaxModifiers.Async : SyntaxModifiers.None);
                var fnChildren = lamDecl.Children;
                if (lamDecl.Parameters.Count == 1 && lamDecl.GetChildForField("parameter") is IdentifierExprSyntax)
                {
                    var withParam = new List<SyntaxNode>(fnChildren.Count + 1) { lamDecl.Parameters[0] };
                    withParam.AddRange(fnChildren);
                    fnChildren = withParam;
                }
                WriteNode(jw, KindFunctionDecl, "Function", vd.Name, fnMods, null, vd.Span, fnChildren);
                break;
            case VariableDeclSyntax vd when vd.IsDeclarator && vd.Children.OfType<IdentifierExprSyntax>().Count(id => id.Role == IdentifierRole.Symbol) > 1:
                var varIds = vd.Children.OfType<IdentifierExprSyntax>().Where(id => id.Role == IdentifierRole.Symbol).ToList();
                var initKids = vd.Children.Where(c => c is not IdentifierExprSyntax && c is not TypeRefSyntax).ToList();
                for (var vi = 0; vi < varIds.Count; vi++)
                {
                    var vName = varIds[vi].Text;
                    var vMods = vd.Modifiers;
                    if (vMods.HasFlag(SyntaxModifiers.Public) || vMods.HasFlag(SyntaxModifiers.Internal))
                    {
                        vMods = (vMods & ~(SyntaxModifiers.Public | SyntaxModifiers.Internal)) |
                            (!string.IsNullOrEmpty(vName) && char.IsUpper(vName[0]) ? SyntaxModifiers.Public : SyntaxModifiers.Internal);
                    }
                    WriteNode(jw, KindVariableDecl, vd.IsConstant ? SubConst : null, vName, vMods, null, vd.Span, vi == 0 ? initKids : Array.Empty<SyntaxNode>());
                }
                break;
            case VariableDeclSyntax vd when !vd.IsDeclarator && vd.GetChildForField("left") is SyntaxList leftList && leftList.Children.OfType<IdentifierExprSyntax>().Count() > 1:
                var leftIds = leftList.Children.OfType<IdentifierExprSyntax>().ToList();
                var rightField = vd.GetChildForField("right") as SyntaxList;
                var rightKids = vd.Children.Where(c => !ReferenceEquals(c, leftList)).ToList();
                for (var li = 0; li < leftIds.Count; li++)
                {
                    IReadOnlyList<SyntaxNode> itemKids = rightField != null && rightField.Children.Count == leftIds.Count
                        ? new[] { rightField.Children[li] }
                        : (li == 0 ? rightKids : Array.Empty<SyntaxNode>());
                    WriteNode(jw, KindVariableDecl, vd.IsConstant ? SubConst : null, leftIds[li].Text, vd.Modifiers, null, vd.Span, itemKids);
                }
                break;
            case VariableDeclSyntax vd when vd.IsDeclarator || !string.IsNullOrEmpty(vd.Name):
                WriteNode(jw, KindVariableDecl, vd.IsConstant ? SubConst : null, vd.Name, vd.Modifiers, null, vd.Span, vd.Children);
                break;
            case ParameterDeclSyntax p:
                if (_currentLang == "go")
                {
                    var multiParamNames = p.Children.OfType<IdentifierExprSyntax>().Where(id => id.Role == IdentifierRole.Symbol).ToList();
                    if (multiParamNames.Count > 1)
                    {
                        foreach (var mpId in multiParamNames)
                        {
                            WriteNode(jw, KindParameter, null, mpId.Text, p.Modifiers, p.Type, p.Span, Array.Empty<SyntaxNode>());
                        }
                        break;
                    }
                }
                WriteNode(jw, KindParameter, null, p.Name, p.Modifiers, p.Type, p.Span, p.Children);
                break;
            case AnnotationSyntax ann:
                if (ann.Document != null && ann.Document.Slice(ann.Span).TrimStart().StartsWith("#", StringComparison.Ordinal))
                {
                    if (ann.Name == "derive")
                    {
                        var annText = ann.Document.Slice(ann.Span);
                        var lp = annText.IndexOf('(');
                        var rp = annText.LastIndexOf(')');
                        if (lp >= 0 && rp > lp)
                        {
                            var inner = annText[(lp + 1)..rp].ToString();
                            foreach (var part in inner.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
                            {
                                WriteNode(jw, KindAnnotation, null, part, SyntaxModifiers.None, null, ann.Span, Array.Empty<SyntaxNode>());
                            }
                            break;
                        }
                    }
                    if (ann.Name is "cfg" or "cfg_attr" or "allow" or "deny" or "warn" or "forbid" or "non_exhaustive" or "default" or "inline" or "must_use")
                    {
                        if (ann.Name is "cfg" or "cfg_attr" &&
                            ann.Document != null &&
                            !ann.Document.Slice(ann.Span).TrimStart().StartsWith("#![", StringComparison.Ordinal) &&
                            ann.Parent is not NamespaceDeclSyntax &&
                            !(ann.Parent is SyntaxDocument && ann.Name != "cfg"))
                        {
                            // Keep #[cfg(test)] on `mod tests` (which is attached via WithAttachedAnnotations),
                            // drop #[cfg(...)] inside blocks or before imports.
                            if (!IsAttachedToNamespaceOrTypeOrFunc(ann))
                            {
                                break;
                            }
                        }
                        WriteNode(jw, KindAnnotation, null, ann.Name, SyntaxModifiers.None, null, ann.Span, Array.Empty<SyntaxNode>());
                        break;
                    }
                }
                var annChildren = ann.Children;
                if (annChildren.Count == 1 && annChildren[0] is CallExprSyntax annCall &&
                    (string.Equals(annCall.MethodName, ann.Name, StringComparison.Ordinal) ||
                     (!string.IsNullOrEmpty(annCall.MethodName) && ann.Name != null && ann.Name.EndsWith("." + annCall.MethodName, StringComparison.Ordinal))))
                {
                    annChildren = annCall.Children;
                }
                WriteNode(jw, KindAnnotation, null, ann.Name, SyntaxModifiers.None, null, ann.Span, annChildren);
                break;
            case ControlFlowStmtSyntax cf when cf.Kind == ControlFlowKind.NoOp && cf.Span.Length == 4 && cf.Document != null && cf.Document.Slice(cf.Span) is "pass":
                break;
            case ControlFlowStmtSyntax cf when cf.Kind == ControlFlowKind.Expression && cf.Children.Count == 0 && cf.Span.Length == 3 && cf.Document != null && cf.Document.Slice(cf.Span) is "...":
                break;
            case ControlFlowStmtSyntax cf when cf.Kind == ControlFlowKind.Expression && cf.Parent is TypeDeclSyntax && cf.Children.Count == 1 && cf.Children[0] is AssignmentExprSyntax pyFieldAssign && pyFieldAssign.Left is IdentifierExprSyntax pyFieldId:
                var pfName = pyFieldId.Text;
                var pfMods = SyntaxModifiers.Public;
                if (!string.IsNullOrEmpty(pfName) && pfName.All(ch => !char.IsLower(ch)))
                {
                    pfMods |= SyntaxModifiers.Const;
                }
                var pfChildren = pyFieldAssign.Right != null ? new SyntaxNode[] { pyFieldAssign.Right } : Array.Empty<SyntaxNode>();
                WriteNode(jw, KindMemberDecl, "Field", pfName, pfMods, null, pyFieldAssign.Span, pfChildren);
                break;
            case ControlFlowStmtSyntax cf when cf.Kind == ControlFlowKind.Expression && (cf.Parent is SyntaxDocument or NamespaceDeclSyntax) && cf.Children.Count == 1 && cf.Children[0] is AssignmentExprSyntax pyAssign && pyAssign.Left is IdentifierExprSyntax pyLeftId && pyAssign.Parent != null:
                var pyName = pyLeftId.Text;
                var pyMods = !string.IsNullOrEmpty(pyName) && pyName.All(ch => !char.IsLower(ch))
                    ? SyntaxModifiers.Const
                    : SyntaxModifiers.None;
                var pyChildren = pyAssign.Right != null ? new SyntaxNode[] { pyAssign.Right } : Array.Empty<SyntaxNode>();
                WriteNode(jw, KindVariableDecl, pyMods.HasFlag(SyntaxModifiers.Const) ? SubConst : null, pyName, pyMods, null, pyAssign.Span, pyChildren);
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
                var lamChildren = lam.Children;
                if (lam.Parameters.Count == 1 && lam.GetChildForField("parameter") is IdentifierExprSyntax)
                {
                    var withParam = new List<SyntaxNode>(lamChildren.Count + 1) { lam.Parameters[0] };
                    withParam.AddRange(lamChildren);
                    lamChildren = withParam;
                }
                WriteNode(jw, KindLambda, lam.IsAsync ? SubAsync : null, null, SyntaxModifiers.None, null, lam.Span, lamChildren);
                break;
            case ReturnStmtSyntax ret:
                WriteNode(jw, KindReturn, null, null, SyntaxModifiers.None, null, ret.Span, ret.Children);
                break;
            case InterpolatedStringExprSyntax interp when interp.Children.Count == 1 && interp.Children[0] is LiteralExprSyntax singleLit:
                WriteNode(jw, KindLiteral, singleLit.LiteralKind.ToString(), null, SyntaxModifiers.None, singleLit.ValueText, interp.Span, singleLit.Children);
                break;
            case InterpolatedStringExprSyntax interp when interp.Children.Count > 1 && interp.Children.All(c => c is LiteralExprSyntax { LiteralKind: LiteralSyntaxKind.String }):
                var rawConcat = interp.Document != null ? interp.Document.Slice(interp.Span).ToString() : string.Concat(interp.Children.Select(c => ((LiteralExprSyntax)c).ValueText));
                WriteNode(jw, KindLiteral, LiteralSyntaxKind.String.ToString(), null, SyntaxModifiers.None, rawConcat.Trim('"', '\''), interp.Span, Array.Empty<SyntaxNode>());
                break;
            case KeyValueExprSyntax kv when kv.Value != null:
                WriteSemanticNode(jw, kv.Value);
                break;
            case KeyValueExprSyntax:
                break;
            case TypeRefSyntax:
                break;
            case SyntaxList sl when sl.Kind == SyntaxListKind.Declarations && sl.Children.Count >= 2 && sl.Children[^1] is DeclarationSyntax decTarget && sl.Children.Take(sl.Children.Count - 1).All(c => c is AnnotationSyntax):
                var decKind = decTarget switch
                {
                    TypeDeclSyntax t => (KindTypeDecl, t.Kind.ToString()),
                    FunctionDeclSyntax f => (KindFunctionDecl, f.Kind.ToString()),
                    _ => (null, null)
                };
                if (decKind.Item1 != null)
                {
                    var decMods = decTarget.Modifiers;
                    var combined = new List<SyntaxNode>(sl.Children.Count - 1 + decTarget.Children.Count);
                    for (var i = 0; i < sl.Children.Count - 1; i++)
                    {
                        combined.Add(sl.Children[i]);
                        if (sl.Children[i] is AnnotationSyntax ann && ann.Name is "staticmethod" or "classmethod")
                        {
                            decMods |= SyntaxModifiers.Static;
                        }
                    }
                    combined.AddRange(decTarget.Children);
                    WriteNode(jw, decKind.Item1, decKind.Item2, decTarget.Name, decMods, null, decTarget.Span, combined);
                }
                else
                {
                    WriteSemanticChildren(jw, sl.Children);
                }
                break;
            default:
                // Transparent structural wrappers (Block, SyntaxList, Argument, Expression wrappers, etc.)
                WriteSemanticChildren(jw, node.Children);
                break;
        }
    }

    private static bool IsAttachedToNamespaceOrTypeOrFunc(AnnotationSyntax ann)
    {
        if (ann.Parent == null) return false;
        var siblings = ann.Parent.Children;
        for (var i = 0; i < siblings.Count; i++)
        {
            if (!ReferenceEquals(siblings[i], ann)) continue;
            for (var j = i + 1; j < siblings.Count; j++)
            {
                if (siblings[j] is AnnotationSyntax) continue;
                return siblings[j] is NamespaceDeclSyntax or TypeDeclSyntax or FunctionDeclSyntax;
            }
            break;
        }
        return false;
    }

    private static bool IsInsideVariableDecl(SyntaxNode node)
    {
        var cur = node.Parent;
        while (cur != null)
        {
            if (cur is VariableDeclSyntax) return true;
            if (cur is TypeDeclSyntax or NamespaceDeclSyntax or SyntaxDocument) return false;
            cur = cur.Parent;
        }
        return false;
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
