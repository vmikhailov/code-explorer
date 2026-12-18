using CodeExplorer.Core.Parser.Syntax;

namespace CodeExplorer.Parsers.Python;

/// <summary>
/// Converts native Tree-sitter Python CST nodes into the Universal AST (<see cref="SyntaxDocument"/>).
/// </summary>
public sealed class PythonSyntaxConverter : TreeSitterSyntaxConverterBase
{
    public static readonly PythonSyntaxConverter Instance = new();

    protected override SyntaxNode CreateSyntaxNode(string rawKind, TextSpan span, string parentRawKind) =>
        rawKind switch
        {
            "module" => new NamespaceDeclSyntax { Span = span },
            "import_statement" or "import_from_statement" => new ImportDeclSyntax { Span = span },

            "class_definition" => new TypeDeclSyntax { Span = span, Kind = TypeSyntaxKind.Class },
            "function_definition" => new FunctionDeclSyntax { Span = span, Kind = FunctionSyntaxKind.Function },

            "identifier" when parentRawKind is "parameters" or "lambda_parameters" => new ParameterDeclSyntax { Span = span },
            "default_parameter" or "typed_parameter" or "typed_default_parameter" =>
                new ParameterDeclSyntax { Span = span },
            "list_splat_pattern" when parentRawKind is "parameters" or "lambda_parameters" =>
                new ParameterDeclSyntax { Span = span, PassingMode = ParameterPassingMode.VariadicArgs },
            "dictionary_splat_pattern" when parentRawKind is "parameters" or "lambda_parameters" =>
                new ParameterDeclSyntax { Span = span, PassingMode = ParameterPassingMode.VariadicKwargs },

            "decorator" => new AnnotationSyntax { Span = span },

            "call" => new CallExprSyntax { Span = span, CallKind = CallSyntaxKind.Method },
            "keyword_argument" => new ArgumentSyntax { Span = span },

            "format_string" or "concatenated_string" => new InterpolatedStringExprSyntax { Span = span },
            "interpolation" => new ParenthesizedExprSyntax { Span = span, IsInterpolation = true },
            "parenthesized_expression" => new ParenthesizedExprSyntax { Span = span },
            "pair" or "aliased_import" => new KeyValueExprSyntax { Span = span },
            "pattern_list" or "tuple_pattern" or "list_pattern" => new PatternSyntax { Span = span, Kind = PatternKind.Array },
            "dict_pattern" => new PatternSyntax { Span = span, Kind = PatternKind.Object },
            "as_pattern" => new PatternSyntax { Span = span, Kind = PatternKind.As },

            "string" => new LiteralExprSyntax { Span = span, LiteralKind = LiteralSyntaxKind.String },
            "integer" => new LiteralExprSyntax { Span = span, LiteralKind = LiteralSyntaxKind.Integer },
            "float" => new LiteralExprSyntax { Span = span, LiteralKind = LiteralSyntaxKind.Float },
            "true" or "false" => new LiteralExprSyntax { Span = span, LiteralKind = LiteralSyntaxKind.Boolean },
            "none" => new LiteralExprSyntax { Span = span, LiteralKind = LiteralSyntaxKind.Null },

            "list" or "list_comprehension" => new CollectionExprSyntax { Span = span, Kind = CollectionSyntaxKind.Array },
            "dictionary" or "dictionary_comprehension" => new CollectionExprSyntax { Span = span, Kind = CollectionSyntaxKind.Dictionary },
            "tuple" => new CollectionExprSyntax { Span = span, Kind = CollectionSyntaxKind.Tuple },
            "set" or "set_comprehension" => new CollectionExprSyntax { Span = span, Kind = CollectionSyntaxKind.Set },

            "identifier" => new IdentifierExprSyntax { Span = span },

            "attribute" or "dotted_name" => new MemberAccessExprSyntax { Span = span },
            "subscript" => new IndexExprSyntax { Span = span },
            "binary_operator" or "boolean_operator" or "comparison_operator" =>
                new BinaryExprSyntax { Span = span },
            "unary_operator" or "not_operator" => new UnaryExprSyntax { Span = span },
            "assignment" or "augmented_assignment" => new AssignmentExprSyntax { Span = span },
            "conditional_expression" => new ConditionalExprSyntax { Span = span },
            "lambda" => new LambdaExprSyntax { Span = span },
            "await" => new UnaryExprSyntax { Span = span, Operator = "await", IsAwait = true },

            "block" => new BlockStmtSyntax { Span = span },
            "if_statement" => new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.If },
            "match_statement" => new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.Switch },
            "for_statement" or "while_statement" => new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.Loop },
            "try_statement" => new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.Try },
            "except_clause" or "except_group_clause" => new CatchClauseSyntax { Span = span },
            "with_statement" => new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.Using },
            "return_statement" or "yield" => new ReturnStmtSyntax { Span = span },
            "raise_statement" => new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.Throw },
            "break_statement" or "continue_statement" =>
                new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.Branch },
            "pass_statement" =>
                new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.NoOp },

            "type" => new TypeRefSyntax { Span = span, Kind = TypeRefKind.Annotation },
            "generic_type" => new TypeRefSyntax { Span = span, Kind = TypeRefKind.Generic },
            "union_type" => new TypeRefSyntax { Span = span, Kind = TypeRefKind.Union },

            "parameters" or "lambda_parameters" => new SyntaxList { Span = span, Kind = SyntaxListKind.Parameters },
            "argument_list" => new SyntaxList { Span = span, Kind = SyntaxListKind.Arguments },
            "type_parameter" => new SyntaxList { Span = span, Kind = SyntaxListKind.TypeParameters },
            "decorated_definition" => new SyntaxList { Span = span, Kind = SyntaxListKind.Declarations },
            "finally_clause" or "else_clause" => new SyntaxList { Span = span, Kind = SyntaxListKind.Clauses },
            "elif_clause" => new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.If },

            "expression_statement" => new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.Expression },

            _ => new SyntaxList { Span = span, Kind = SyntaxListKind.General }
        };

    protected override void PopulateSyntaxNode(SyntaxNode node, SyntaxDocument doc)
    {
        base.PopulateSyntaxNode(node, doc);

        switch (node)
        {
            case CatchClauseSyntax cc when cc.ExceptionType == null:
                var excNode = FindFirstExceptionTypeRecursive(cc);
                if (excNode != null)
                {
                    cc.ExceptionType = new TypeRefSyntax
                    {
                        Span = excNode.Span,
                        NameSlice = new SourceSlice(excNode.Span.StartByte, excNode.Span.Length),
                        Document = cc.Document,
                        Parent = cc
                    };
                }
                break;

            case TypeDeclSyntax ty:
                ApplyPythonVisibility(ty, ty.Name);
                break;

            case FunctionDeclSyntax fn:
                var inClass = IsInsideClass(fn);
                if (inClass)
                {
                    fn.Kind = fn.Name == "__init__"
                        ? FunctionSyntaxKind.Constructor
                        : FunctionSyntaxKind.Method;
                }
                ApplyPythonVisibility(fn, fn.Name);
                if (doc.Slice(fn.Span).TrimStart().StartsWith("async ", StringComparison.Ordinal))
                {
                    fn.Modifiers |= SyntaxModifiers.Async;
                }
                break;

            case ParameterDeclSyntax param:
                if (string.IsNullOrEmpty(param.Name))
                {
                    var id = FindFirstIdentifierRecursive(param);
                    if (id != null)
                    {
                        param.NameSlice = new SourceSlice(id.Span.StartByte, id.Span.Length);
                    }
                }
                var pText = doc.Slice(param.Span).TrimStart();
                if (pText.StartsWith("**", StringComparison.Ordinal))
                {
                    param.PassingMode = ParameterPassingMode.VariadicKwargs;
                }
                else if (pText.StartsWith("*", StringComparison.Ordinal))
                {
                    param.PassingMode = ParameterPassingMode.VariadicArgs;
                }
                break;

            case AnnotationSyntax ann:
                var decTarget = ann.Children.FirstOrDefault(c => c is CallExprSyntax or MemberAccessExprSyntax or IdentifierExprSyntax);
                if (decTarget is CallExprSyntax decCall && decCall.Callee != null)
                {
                    ann.NameSlice = new SourceSlice(decCall.Callee.Span.StartByte, decCall.Callee.Span.Length);
                }
                else if (decTarget is MemberAccessExprSyntax decMem)
                {
                    ann.NameSlice = new SourceSlice(decMem.Span.StartByte, decMem.Span.Length);
                }
                break;

            case ImportDeclSyntax imp:
                if (string.IsNullOrEmpty(imp.Alias))
                {
                    var aliased = imp.FirstChildOfType<KeyValueExprSyntax>();
                    if (aliased?.Value is IdentifierExprSyntax aliasId)
                    {
                        imp.Alias = aliasId.Text;
                    }
                    else if (aliased?.Children.LastOrDefault() is IdentifierExprSyntax lastAliasId)
                    {
                        imp.Alias = lastAliasId.Text;
                    }
                }
                break;

            case IdentifierExprSyntax idExpr when idExpr.Role == IdentifierRole.Symbol && idExpr.NameSpan is "self" or "cls":
                idExpr.Role = IdentifierRole.Self;
                break;

            case CallExprSyntax callExpr:
                var fnNode = callExpr.GetChildForField("function");
                if (fnNode is ExprSyntax fnExpr) callExpr.Callee = fnExpr;
                if (fnNode is MemberAccessExprSyntax memberCallee)
                {
                    callExpr.Receiver = memberCallee.Object;
                    callExpr.MethodNameSlice = memberCallee.MemberNameSlice;
                    if (memberCallee.HasExplicitMemberName) callExpr.MethodName = memberCallee.MemberName;
                }
                else if (fnNode != null)
                {
                    var fnSpan = doc.Slice(fnNode.Span);
                    callExpr.CallKind = fnSpan.Length > 0 && char.IsUpper(fnSpan[0])
                        ? CallSyntaxKind.Constructor
                        : CallSyntaxKind.Function;
                    callExpr.MethodNameSlice = new SourceSlice(fnNode.Span.StartByte, fnNode.Span.Length);
                }
                break;

            case MemberAccessExprSyntax memExpr:
                var objNode = memExpr.GetChildForField("object");
                var propNode = memExpr.GetChildForField("attribute");
                if (objNode is ExprSyntax objExpr) memExpr.Object = objExpr;
                if (propNode != null) memExpr.MemberNameSlice = new SourceSlice(propNode.Span.StartByte, propNode.Span.Length);
                break;
        }
    }

    private static SyntaxNode? FindFirstExceptionTypeRecursive(SyntaxNode node)
    {
        for (var i = 0; i < node.Children.Count; i++)
        {
            var c = node.Children[i];
            if (c is BlockStmtSyntax) continue;
            if (c is IdentifierExprSyntax or MemberAccessExprSyntax or TypeRefSyntax) return c;
            var nested = FindFirstExceptionTypeRecursive(c);
            if (nested != null) return nested;
        }
        return null;
    }

    private static IdentifierExprSyntax? FindFirstIdentifierRecursive(SyntaxNode node)
    {
        for (var i = 0; i < node.Children.Count; i++)
        {
            var c = node.Children[i];
            if (c is IdentifierExprSyntax id) return id;
            var nested = FindFirstIdentifierRecursive(c);
            if (nested != null) return nested;
        }
        return null;
    }

    private static bool IsInsideClass(SyntaxNode node)
    {
        var cur = node.Parent;
        while (cur != null)
        {
            if (cur is TypeDeclSyntax) return true;
            if (cur is FunctionDeclSyntax or NamespaceDeclSyntax or SyntaxDocument) return false;
            cur = cur.Parent;
        }
        return false;
    }

    private static void ApplyPythonVisibility(DeclarationSyntax decl, string name)
    {
        if (string.IsNullOrEmpty(name)) return;
        if (name.StartsWith("__", StringComparison.Ordinal) && !name.EndsWith("__", StringComparison.Ordinal))
        {
            decl.Modifiers |= SyntaxModifiers.Private;
        }
        else if (name.StartsWith("_", StringComparison.Ordinal) && !name.StartsWith("__", StringComparison.Ordinal))
        {
            decl.Modifiers |= SyntaxModifiers.Protected;
        }
        else
        {
            decl.Modifiers |= SyntaxModifiers.Public;
        }
    }
}

