using CodeExplorer.Core.Parser.Syntax;

namespace CodeExplorer.Parsers.Rust;

/// <summary>
/// Converts native Tree-sitter Rust CST nodes into the Universal AST (<see cref="SyntaxDocument"/>).
/// </summary>
public sealed class RustSyntaxConverter : TreeSitterSyntaxConverterBase
{
    public static readonly RustSyntaxConverter Instance = new();

    protected override SyntaxNode CreateSyntaxNode(string rawKind, TextSpan span, string parentRawKind) =>
        rawKind switch
        {
            "mod_item" => new NamespaceDeclSyntax { Span = span },
            "use_declaration" or "extern_crate_declaration" => new ImportDeclSyntax { Span = span },

            "struct_item" => new TypeDeclSyntax { Span = span, Kind = TypeSyntaxKind.Struct },
            "enum_item" => new TypeDeclSyntax { Span = span, Kind = TypeSyntaxKind.Enum },
            "trait_item" => new TypeDeclSyntax { Span = span, Kind = TypeSyntaxKind.Trait },
            "type_item" => new TypeDeclSyntax { Span = span, Kind = TypeSyntaxKind.TypeAlias },
            "union_item" => new TypeDeclSyntax { Span = span, Kind = TypeSyntaxKind.Union },

            "impl_item" => new ImplDeclSyntax { Span = span },

            "function_item" or "function_signature_item" =>
                new FunctionDeclSyntax { Span = span, Kind = FunctionSyntaxKind.Function },
            "macro_definition" =>
                new FunctionDeclSyntax { Span = span, Kind = FunctionSyntaxKind.Macro },

            "parameter" or "self_parameter" =>
                new ParameterDeclSyntax { Span = span, PassingMode = rawKind == "self_parameter" ? ParameterPassingMode.Receiver : ParameterPassingMode.Value },
            "identifier" or "mut_pattern" or "unit_expression" when parentRawKind == "closure_parameters" =>
                new ParameterDeclSyntax { Span = span },
            "variadic_parameter" =>
                new ParameterDeclSyntax { Span = span, PassingMode = ParameterPassingMode.VariadicArgs },

            "field_declaration" => new MemberDeclSyntax { Span = span, Kind = MemberSyntaxKind.Field },
            "enum_variant" => new MemberDeclSyntax { Span = span, Kind = MemberSyntaxKind.EnumMember },
            "const_item" => new MemberDeclSyntax { Span = span, Kind = MemberSyntaxKind.Constant },
            "static_item" => new MemberDeclSyntax { Span = span, Kind = MemberSyntaxKind.Field },

            "let_declaration" => new VariableDeclSyntax { Span = span },

            "attribute_item" or "inner_attribute_item" => new AnnotationSyntax { Span = span },
            "field_initializer" => new KeyValueExprSyntax { Span = span },
            "parenthesized_expression" => new ParenthesizedExprSyntax { Span = span },
            "type_cast_expression" or "generic_function" =>
                new TypeCastExprSyntax { Span = span, IsGenericInstantiation = rawKind == "generic_function" },
            "trait_bounds" => new BaseTypeClauseSyntax { Span = span },
            "tuple_struct_pattern" or "struct_pattern" or "tuple_pattern" or "slice_pattern" or "or_pattern" or "ref_pattern" or "mut_pattern" =>
                new PatternSyntax { Span = span, Kind = PatternKind.Binding },

            "call_expression" => new CallExprSyntax { Span = span, CallKind = CallSyntaxKind.Method },
            "macro_invocation" => new CallExprSyntax { Span = span, CallKind = CallSyntaxKind.Macro },

            "string_literal" when parentRawKind != "match_pattern" => new LiteralExprSyntax { Span = span, LiteralKind = LiteralSyntaxKind.String },
            "raw_string_literal" when parentRawKind != "match_pattern" => new LiteralExprSyntax { Span = span, LiteralKind = LiteralSyntaxKind.RawString },
            "char_literal" when parentRawKind != "match_pattern" => new LiteralExprSyntax { Span = span, LiteralKind = LiteralSyntaxKind.Char },
            "integer_literal" when parentRawKind is not ("field_expression" or "match_pattern" or "token_tree") => new LiteralExprSyntax { Span = span, LiteralKind = LiteralSyntaxKind.Integer },
            "float_literal" when parentRawKind != "token_tree" => new LiteralExprSyntax { Span = span, LiteralKind = LiteralSyntaxKind.Float },
            "boolean_literal" when parentRawKind is not ("match_pattern" or "token_tree") => new LiteralExprSyntax { Span = span, LiteralKind = LiteralSyntaxKind.Boolean },

            "array_expression" => new CollectionExprSyntax { Span = span, Kind = CollectionSyntaxKind.Array },
            "struct_expression" => new CollectionExprSyntax { Span = span, Kind = CollectionSyntaxKind.Object },
            "tuple_expression" => new CollectionExprSyntax { Span = span, Kind = CollectionSyntaxKind.Tuple },

            "identifier" =>
                new IdentifierExprSyntax { Span = span },
            "type_identifier" =>
                new IdentifierExprSyntax { Span = span, Role = IdentifierRole.Type },
            "field_identifier" =>
                new IdentifierExprSyntax { Span = span, Role = IdentifierRole.Member },
            "self" =>
                new IdentifierExprSyntax { Span = span, Role = IdentifierRole.Self },
            "super" or "crate" =>
                new IdentifierExprSyntax { Span = span, Role = IdentifierRole.Super },

            "field_expression" => new MemberAccessExprSyntax { Span = span },
            "scoped_identifier" => new MemberAccessExprSyntax { Span = span, Operator = "::" },
            "index_expression" => new IndexExprSyntax { Span = span },
            "binary_expression" => new BinaryExprSyntax { Span = span },
            "unary_expression" or "reference_expression" or "pointer_expression" =>
                new UnaryExprSyntax { Span = span },
            "assignment_expression" or "compound_assignment_expr" =>
                new AssignmentExprSyntax { Span = span },
            "closure_expression" => new LambdaExprSyntax { Span = span },
            "await_expression" => new UnaryExprSyntax { Span = span, Operator = "await", IsAwait = true },
            "try_expression" => new UnaryExprSyntax { Span = span, Operator = "?", IsTryPropagate = true },

            "block" or "unsafe_block" =>
                new BlockStmtSyntax { Span = span, IsUnsafe = rawKind == "unsafe_block" },
            "if_expression" => new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.If },
            "match_expression" => new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.Switch },
            "loop_expression" or "while_expression" or "for_expression" =>
                new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.Loop },
            "return_expression" => new ReturnStmtSyntax { Span = span },
            "break_expression" or "continue_expression" =>
                new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.Branch },
            "empty_statement" =>
                new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.NoOp },

            "generic_type" => new TypeRefSyntax { Span = span, Kind = TypeRefKind.Generic },
            "reference_type" => new TypeRefSyntax { Span = span, Kind = TypeRefKind.Reference },
            "pointer_type" => new TypeRefSyntax { Span = span, Kind = TypeRefKind.Pointer },
            "tuple_type" => new TypeRefSyntax { Span = span, Kind = TypeRefKind.Tuple },
            "array_type" => new TypeRefSyntax { Span = span, Kind = TypeRefKind.Array },
            "function_type" => new TypeRefSyntax { Span = span, Kind = TypeRefKind.Function },
            "scoped_type_identifier" => new TypeRefSyntax { Span = span, Kind = TypeRefKind.Named },
            "primitive_type" => new TypeRefSyntax { Span = span, Kind = TypeRefKind.Predefined },

            "parameters" or "closure_parameters" => new SyntaxList { Span = span, Kind = SyntaxListKind.Parameters },
            "arguments" or "token_tree" => new SyntaxList { Span = span, Kind = SyntaxListKind.Arguments },
            "type_parameters" => new SyntaxList { Span = span, Kind = SyntaxListKind.TypeParameters },
            "type_arguments" => new SyntaxList { Span = span, Kind = SyntaxListKind.TypeArguments },
            "declaration_list" or "field_declaration_list" or "enum_variant_list" =>
                new SyntaxList { Span = span, Kind = SyntaxListKind.Declarations },
            "match_block" =>
                new SyntaxList { Span = span, Kind = SyntaxListKind.SwitchArms },
            "use_list" => new SyntaxList { Span = span, Kind = SyntaxListKind.Imports },
            "visibility_modifier" => new SyntaxList { Span = span, Kind = SyntaxListKind.Attributes },

            "expression_statement" => new SyntaxList { Span = span, Kind = SyntaxListKind.General },

            _ => new SyntaxList { Span = span, Kind = SyntaxListKind.General }
        };

    protected override void PopulateSyntaxNode(SyntaxNode node, SyntaxDocument doc)
    {
        base.PopulateSyntaxNode(node, doc);

        switch (node)
        {
            case ImportDeclSyntax imp when string.IsNullOrEmpty(imp.ModulePath):
                var impSpan = doc.Slice(imp.Span).Trim();
                var useIdx = impSpan.IndexOf("use ", StringComparison.Ordinal);
                if (useIdx >= 0)
                {
                    var body = impSpan[(useIdx + 4)..].TrimEnd(';').Trim();
                    if (body.EndsWith("::*", StringComparison.Ordinal))
                    {
                        imp.IsWildcard = true;
                        body = body[..^3].TrimEnd();
                    }
                    var asIdx = body.LastIndexOf(" as ", StringComparison.Ordinal);
                    if (asIdx > 0 && body.IndexOf('{') < 0)
                    {
                        imp.Alias = body[(asIdx + 4)..].Trim().ToString();
                        body = body[..asIdx].Trim();
                    }
                    if (!body.IsEmpty)
                    {
                        imp.ModulePath = body.ToString();
                    }
                }
                break;

            case AnnotationSyntax ann when string.IsNullOrEmpty(ann.Name):
                var aText = doc.Slice(ann.Span).Trim();
                if (aText.StartsWith("#[", StringComparison.Ordinal) && aText.EndsWith("]", StringComparison.Ordinal))
                {
                    var inner = aText[2..^1].Trim();
                    var pIdx = inner.IndexOf('(');
                    if (pIdx > 0) inner = inner[..pIdx].Trim();
                    var colIdx = inner.LastIndexOf("::", StringComparison.Ordinal);
                    if (colIdx >= 0) inner = inner[(colIdx + 2)..];
                    if (!inner.IsEmpty)
                    {
                        var off = doc.Slice(ann.Span).IndexOf(inner, StringComparison.Ordinal);
                        if (off >= 0)
                            ann.NameSlice = new SourceSlice(ann.Span.StartByte + off, inner.Length);
                    }
                }
                break;

            case FunctionDeclSyntax fn:
                if (IsInsideImpl(fn))
                {
                    fn.Kind = FunctionSyntaxKind.Method;
                }
                var fnText = doc.Slice(fn.Span).TrimStart();
                if (fnText.Contains("async fn ", StringComparison.Ordinal))
                {
                    fn.Modifiers |= SyntaxModifiers.Async;
                }
                break;

            case ParameterDeclSyntax param:
                var pSpan = doc.Slice(param.Span).TrimStart();
                if (pSpan.StartsWith("_:", StringComparison.Ordinal) || pSpan.StartsWith("_ ", StringComparison.Ordinal))
                {
                    param.NameSlice = new SourceSlice(param.Span.StartByte + (doc.Slice(param.Span).Length - pSpan.Length), 1);
                }
                if (pSpan.StartsWith("mut ", StringComparison.Ordinal) || pSpan.StartsWith("&mut ", StringComparison.Ordinal))
                {
                    param.Modifiers |= SyntaxModifiers.Mutable;
                }
                break;

            case VariableDeclSyntax vd when !vd.HasName:
                var patNode = vd.GetChildForField("pattern");
                if (patNode != null)
                {
                    vd.NameSlice = new SourceSlice(patNode.Span.StartByte, patNode.Span.Length);
                }
                else
                {
                    var vdText = doc.Slice(vd.Span).TrimStart();
                    if (vdText.StartsWith("let _", StringComparison.Ordinal))
                    {
                        var usIdx = vdText.IndexOf('_');
                        vd.NameSlice = new SourceSlice(vd.Span.StartByte + (doc.Slice(vd.Span).Length - vdText.Length) + usIdx, 1);
                    }
                }
                if (doc.Slice(vd.Span).TrimStart().StartsWith("let mut ", StringComparison.Ordinal))
                {
                    vd.Modifiers |= SyntaxModifiers.Mutable;
                }
                break;

            case CallExprSyntax callExpr:
                var fnNode = callExpr.GetChildForField("function") ?? callExpr.GetChildForField("macro");
                if (fnNode is TypeCastExprSyntax { IsGenericInstantiation: true } genFn)
                {
                    fnNode = genFn.GetChildForField("function") ?? genFn.Children.FirstOrDefault() ?? fnNode;
                }
                if (fnNode is ExprSyntax fnExpr) callExpr.Callee = fnExpr;
                if (fnNode is MemberAccessExprSyntax memberCallee)
                {
                    if (memberCallee.Operator == "::" && callExpr.CallKind == CallSyntaxKind.Method)
                    {
                        callExpr.CallKind = CallSyntaxKind.Function;
                    }
                    callExpr.Receiver = memberCallee.Object;
                    callExpr.MethodNameSlice = memberCallee.MemberNameSlice;
                    if (memberCallee.HasExplicitMemberName) callExpr.MethodName = memberCallee.MemberName;
                }
                else if (fnNode != null)
                {
                    if (callExpr.CallKind == CallSyntaxKind.Method)
                    {
                        callExpr.CallKind = CallSyntaxKind.Function;
                    }
                    var fnRaw = doc.Slice(fnNode.Span);
                    var genIdx = fnRaw.IndexOf("::<", StringComparison.Ordinal);
                    var fnLen = genIdx > 0 ? genIdx : fnNode.Span.Length;
                    callExpr.MethodNameSlice = new SourceSlice(fnNode.Span.StartByte, fnLen);
                }
                break;

            case MemberAccessExprSyntax memExpr:
                var objNode = memExpr.GetChildForField("value") ?? memExpr.GetChildForField("path");
                var propNode = memExpr.GetChildForField("field") ?? memExpr.GetChildForField("name");
                if (objNode is ExprSyntax objExpr)
                {
                    memExpr.Object = objExpr;
                }
                else if (objNode != null)
                {
                    memExpr.Object = new IdentifierExprSyntax
                    {
                        Span = objNode.Span,
                        Document = objNode.Document,
                        Parent = memExpr
                    };
                }
                if (propNode != null) memExpr.MemberNameSlice = new SourceSlice(propNode.Span.StartByte, propNode.Span.Length);
                break;
        }
    }

    private static bool IsInsideImpl(SyntaxNode node)
    {
        var cur = node.Parent;
        while (cur != null)
        {
            if (cur is ImplDeclSyntax or TypeDeclSyntax { Kind: TypeSyntaxKind.Trait }) return true;
            if (cur is TypeDeclSyntax or FunctionDeclSyntax or NamespaceDeclSyntax or SyntaxDocument) return false;
            cur = cur.Parent;
        }
        return false;
    }
}

