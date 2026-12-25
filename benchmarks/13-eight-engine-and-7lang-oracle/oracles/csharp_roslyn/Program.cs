using System.Text.Json;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;

if (args.Length < 3) {
    Console.Error.WriteLine("usage: CSharpOracle <repo_dir> <src_subpath> <out_json>");
    return 2;
}

var repoDir = Path.GetFullPath(args[0]);
var srcDir = Path.GetFullPath(Path.Combine(repoDir, args[1]));
var outJson = Path.GetFullPath(args[2]);

string? NormRel(string? path) {
    if (string.IsNullOrEmpty(path)) return null;
    var rel = Path.GetRelativePath(repoDir, Path.GetFullPath(path)).Replace('\\', '/');
    if (rel.StartsWith("..") || !rel.EndsWith(".cs", StringComparison.OrdinalIgnoreCase)) return null;
    if (rel.Contains("/obj/") || rel.Contains("/bin/")) return null;
    return rel;
}

var csFiles = Directory.GetFiles(srcDir, "*.cs", SearchOption.AllDirectories)
    .Where(f => !f.Replace('\\', '/').Contains("/obj/") && !f.Replace('\\', '/').Contains("/bin/"))
    .OrderBy(f => f, StringComparer.Ordinal)
    .ToList();

var parseOpts = CSharpParseOptions.Default.WithLanguageVersion(LanguageVersion.Preview)
    .WithPreprocessorSymbols("NET8_0", "NET8_0_OR_GREATER", "NET6_0_OR_GREATER");

var trees = csFiles.Select(f => CSharpSyntaxTree.ParseText(File.ReadAllText(f), parseOpts, f)).ToList();

// Gather .NET runtime assemblies for full Roslyn type resolution
var tpa = (AppContext.GetData("TRUSTED_PLATFORM_ASSEMBLIES") as string ?? "")
    .Split(Path.PathSeparator, StringSplitOptions.RemoveEmptyEntries)
    .Distinct(StringComparer.OrdinalIgnoreCase)
    .Select(p => MetadataReference.CreateFromFile(p))
    .ToList();

var compilation = CSharpCompilation.Create(
    "OracleTarget",
    trees,
    tpa,
    new CSharpCompilationOptions(OutputKind.DynamicallyLinkedLibrary));

var prodFiles = trees.Select(t => NormRel(t.FilePath)!).Where(x => x != null).Distinct().OrderBy(x => x).ToList();
var prodFilesSet = prodFiles.ToHashSet(StringComparer.Ordinal);

// Map interface/virtual methods -> all concrete overriding/implementing methods in the compilation
var allTypes = new List<INamedTypeSymbol>();
void CollectTypes(INamespaceOrTypeSymbol sym) {
    if (sym is INamedTypeSymbol nt) {
        allTypes.Add(nt);
        foreach (var m in nt.GetTypeMembers()) CollectTypes(m);
    } else if (sym is INamespaceSymbol ns) {
        foreach (var m in ns.GetMembers()) CollectTypes(m);
    }
}
CollectTypes(compilation.Assembly.GlobalNamespace);

var implMap = new Dictionary<IMethodSymbol, List<IMethodSymbol>>(SymbolEqualityComparer.Default);
foreach (var ty in allTypes) {
    if (ty.TypeKind == TypeKind.Interface || ty.IsAbstract) continue;
    foreach (var iface in ty.AllInterfaces) {
        foreach (var im in iface.GetMembers().OfType<IMethodSymbol>()) {
            var impl = ty.FindImplementationForInterfaceMember(im) as IMethodSymbol;
            if (impl != null) {
                var orig = im.OriginalDefinition;
                if (!implMap.TryGetValue(orig, out var list)) implMap[orig] = list = new();
                list.Add(impl.OriginalDefinition);
            }
        }
    }
    foreach (var m in ty.GetMembers().OfType<IMethodSymbol>()) {
        var ov = m.OverriddenMethod?.OriginalDefinition;
        while (ov != null) {
            if (!implMap.TryGetValue(ov, out var list)) implMap[ov] = list = new();
            list.Add(m.OriginalDefinition);
            ov = ov.OverriddenMethod?.OriginalDefinition;
        }
    }
}

string CleanCsMethodName(IMethodSymbol m) {
    if (m.MethodKind == MethodKind.Constructor) return m.ContainingType.Name;
    var n = m.Name;
    var dot = n.LastIndexOf('.');
    return dot >= 0 ? n[(dot + 1)..] : n;
}

(string File, string Name, int Line)? SymLoc(IMethodSymbol m) {
    var orig = m.ReducedFrom ?? m.OriginalDefinition;
    var loc = orig.Locations.FirstOrDefault(l => l.IsInSource);
    if (loc == null) return null;
    var rel = NormRel(loc.SourceTree?.FilePath);
    if (rel == null || !prodFilesSet.Contains(rel)) return null;
    var line = loc.GetLineSpan().StartLinePosition.Line + 1;
    var name = CleanCsMethodName(orig);
    return (rel, name, line);
}

var prodFuncs = new List<object>();
var seenFuncs = new HashSet<(string, string)>();
var directCalls = new Dictionary<(string, string, string, string), object>();
var ifaceDecls = new Dictionary<(string, string, string, string), object>();
var ifaceImpls = new Dictionary<(string, string, string, string), object>();
var funcRefs = new Dictionary<(string, string, string, string), object>();

void AddEdge(Dictionary<(string, string, string, string), object> dict, string cf, string cn, string tf, string tn, int line, string kind) {
    var k = (cf, cn, tf, tn);
    if (!dict.ContainsKey(k)) {
        dict[k] = new { caller_file = cf, caller_name = cn, callee_file = tf, callee_name = tn, line, kind };
    }
}

foreach (var tree in trees) {
    var cf = NormRel(tree.FilePath);
    if (cf == null) continue;
    var model = compilation.GetSemanticModel(tree);
    var root = tree.GetRoot();

    foreach (var decl in root.DescendantNodes().OfType<BaseMethodDeclarationSyntax>()) {
        var mSym = model.GetDeclaredSymbol(decl);
        if (mSym == null) continue;
        var callerName = CleanCsMethodName(mSym);
        var line = decl.GetLocation().GetLineSpan().StartLinePosition.Line + 1;
        if (seenFuncs.Add((cf, callerName))) {
            prodFuncs.Add(new { file = cf, name = callerName, line });
        }

        foreach (var inv in decl.DescendantNodes().OfType<InvocationExpressionSyntax>()) {
            var info = model.GetSymbolInfo(inv);
            var target = (info.Symbol ?? info.CandidateSymbols.FirstOrDefault()) as IMethodSymbol;
            if (target == null) continue;
            var orig = (target.ReducedFrom ?? target.OriginalDefinition);
            if (orig.MethodKind is MethodKind.LocalFunction or MethodKind.AnonymousFunction or MethodKind.DelegateInvoke) continue;
            var loc = SymLoc(orig);
            if (loc == null) continue;
            var invLine = inv.GetLocation().GetLineSpan().StartLinePosition.Line + 1;
            var isIface = orig.ContainingType?.TypeKind == TypeKind.Interface || orig.IsAbstract;
            if (isIface) {
                AddEdge(ifaceDecls, cf, callerName, loc.Value.File, loc.Value.Name, invLine, "interface_decl");
                if (implMap.TryGetValue(orig, out var impls)) {
                    foreach (var im in impls) {
                        var iloc = SymLoc(im);
                        if (iloc != null) AddEdge(ifaceImpls, cf, callerName, iloc.Value.File, iloc.Value.Name, invLine, "interface_impl");
                    }
                }
            } else {
                AddEdge(directCalls, cf, callerName, loc.Value.File, loc.Value.Name, invLine, "direct");
                if ((orig.IsVirtual || orig.IsOverride) && implMap.TryGetValue(orig, out var impls)) {
                    foreach (var im in impls) {
                        var iloc = SymLoc(im);
                        if (iloc != null) AddEdge(ifaceImpls, cf, callerName, iloc.Value.File, iloc.Value.Name, invLine, "interface_impl");
                    }
                }
            }
        }
    }
}

var output = new {
    repo = Path.GetFileName(repoDir),
    language = "csharp",
    oracle_kind = "roslyn",
    prod_files = prodFiles,
    prod_funcs = prodFuncs,
    direct_calls = directCalls.Values.ToList(),
    interface_decls = ifaceDecls.Values.ToList(),
    interface_impls = ifaceImpls.Values.ToList(),
    func_value_refs = funcRefs.Values.ToList(),
};

Directory.CreateDirectory(Path.GetDirectoryName(outJson)!);
File.WriteAllText(outJson, JsonSerializer.Serialize(output, new JsonSerializerOptions { WriteIndented = true }));
Console.WriteLine($"C# Roslyn Oracle ({output.repo}): {prodFiles.Count} prod files | {prodFuncs.Count} funcs | {directCalls.Count} direct calls | {ifaceDecls.Count} iface decls | {ifaceImpls.Count} iface impls");
return 0;
