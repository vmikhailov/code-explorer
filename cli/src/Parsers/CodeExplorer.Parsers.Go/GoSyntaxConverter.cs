using CodeExplorer.Core.Parser.Syntax;

namespace CodeExplorer.Parsers.Go;

/// <summary>
/// Converts native Tree-sitter Go CST nodes into the Universal AST (<see cref="SyntaxDocument"/>).
/// </summary>
public sealed class GoSyntaxConverter : TreeSitterSyntaxConverterBase
{
    public static readonly GoSyntaxConverter Instance = new();

    protected override SyntaxNode CreateSyntaxNode(string rawKind, TextSpan span, string parentRawKind) =>
        rawKind switch
        {
            "package_clause" => new NamespaceDeclSyntax { Span = span },
            "import_declaration" => new SyntaxList { Span = span, Kind = SyntaxListKind.Imports },
            "import_spec" => new ImportDeclSyntax { Span = span },

            "type_spec" => new TypeDeclSyntax { Span = span, Kind = TypeSyntaxKind.Struct },
            "struct_type" or "interface_type" => new SyntaxList { Span = span, Kind = SyntaxListKind.Declarations },
            "field_declaration" when parentRawKind == "field_declaration_list" => new MemberDeclSyntax { Span = span, Kind = MemberSyntaxKind.Field },

            "function_declaration" => new FunctionDeclSyntax { Span = span, Kind = FunctionSyntaxKind.Function },
            "method_declaration" => new FunctionDeclSyntax { Span = span, Kind = FunctionSyntaxKind.Method },

            "parameter_declaration" =>
                new ParameterDeclSyntax { Span = span },
            "variadic_parameter_declaration" =>
                new ParameterDeclSyntax { Span = span, PassingMode = ParameterPassingMode.VariadicArgs },

            "field_declaration" => new MemberDeclSyntax { Span = span, Kind = MemberSyntaxKind.Field },
            "const_spec" => new MemberDeclSyntax { Span = span, Kind = MemberSyntaxKind.Constant },

            "var_spec" =>
                new VariableDeclSyntax { Span = span, IsConstant = false, IsDeclarator = true },
            "var_declaration" or "short_var_declaration" =>
                new VariableDeclSyntax { Span = span, IsConstant = false },
            "const_declaration" =>
                new VariableDeclSyntax { Span = span, IsConstant = true },

            "call_expression" => new CallExprSyntax { Span = span, CallKind = CallSyntaxKind.Method },

            "interpreted_string_literal" => new LiteralExprSyntax { Span = span, LiteralKind = LiteralSyntaxKind.String },
            "raw_string_literal" => new LiteralExprSyntax { Span = span, LiteralKind = LiteralSyntaxKind.RawString },
            "rune_literal" => new LiteralExprSyntax { Span = span, LiteralKind = LiteralSyntaxKind.Char },
            "int_literal" => new LiteralExprSyntax { Span = span, LiteralKind = LiteralSyntaxKind.Integer },
            "float_literal" => new LiteralExprSyntax { Span = span, LiteralKind = LiteralSyntaxKind.Float },
            "true" or "false" => new LiteralExprSyntax { Span = span, LiteralKind = LiteralSyntaxKind.Boolean },
            "nil" => new LiteralExprSyntax { Span = span, LiteralKind = LiteralSyntaxKind.Null },

            "composite_literal" or "literal_value" =>
                new CollectionExprSyntax { Span = span, Kind = CollectionSyntaxKind.Initializer },
            "keyed_element" =>
                new KeyValueExprSyntax { Span = span },
            "parenthesized_expression" or "literal_element" =>
                new ParenthesizedExprSyntax { Span = span },
            "type_conversion_expression" or "type_assertion_expression" =>
                new TypeCastExprSyntax { Span = span },

            "identifier" or "package_identifier" =>
                new IdentifierExprSyntax { Span = span },
            "type_identifier" =>
                new IdentifierExprSyntax { Span = span, Role = IdentifierRole.Type },
            "field_identifier" =>
                new IdentifierExprSyntax { Span = span, Role = IdentifierRole.Member },

            "selector_expression" => new MemberAccessExprSyntax { Span = span },
            "index_expression" or "slice_expression" => new IndexExprSyntax { Span = span },
            "binary_expression" => new BinaryExprSyntax { Span = span },
            "unary_expression" => new UnaryExprSyntax { Span = span },
            "assignment_statement" => new AssignmentExprSyntax { Span = span },
            "func_literal" => new LambdaExprSyntax { Span = span },

            "block" or "statement_list" => new BlockStmtSyntax { Span = span },
            "if_statement" => new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.If },
            "expression_switch_statement" or "type_switch_statement" or "select_statement" =>
                new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.Switch },
            "for_statement" => new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.Loop },
            "defer_statement" => new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.Defer },
            "go_statement" => new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.Goroutine },
            "return_statement" => new ReturnStmtSyntax { Span = span },
            "break_statement" or "continue_statement" or "goto_statement" or "fallthrough_statement" =>
                new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.Branch },
            "empty_statement" =>
                new ControlFlowStmtSyntax { Span = span, Kind = ControlFlowKind.NoOp },

            "qualified_type" => new TypeRefSyntax { Span = span, Kind = TypeRefKind.Named },
            "generic_type" or "map_type" => new TypeRefSyntax { Span = span, Kind = TypeRefKind.Generic },
            "pointer_type" => new TypeRefSyntax { Span = span, Kind = TypeRefKind.Pointer },
            "slice_type" => new TypeRefSyntax { Span = span, Kind = TypeRefKind.Slice },
            "array_type" => new TypeRefSyntax { Span = span, Kind = TypeRefKind.Array },
            "channel_type" => new TypeRefSyntax { Span = span, Kind = TypeRefKind.Channel },
            "function_type" => new TypeRefSyntax { Span = span, Kind = TypeRefKind.Function },

            "parameter_list" => new SyntaxList { Span = span, Kind = SyntaxListKind.Parameters },
            "argument_list" => new SyntaxList { Span = span, Kind = SyntaxListKind.Arguments },
            "type_parameter_list" => new SyntaxList { Span = span, Kind = SyntaxListKind.TypeParameters },
            "type_arguments" => new SyntaxList { Span = span, Kind = SyntaxListKind.TypeArguments },
            "field_declaration_list" or "interface_body" or "type_declaration" => new SyntaxList { Span = span, Kind = SyntaxListKind.Declarations },
            "import_spec_list" => new SyntaxList { Span = span, Kind = SyntaxListKind.Imports },
            "expression_list" => new SyntaxList { Span = span, Kind = SyntaxListKind.Expressions },

            "expression_statement" => new SyntaxList { Span = span, Kind = SyntaxListKind.General },

            _ => new SyntaxList { Span = span, Kind = SyntaxListKind.General }
        };

    protected override void PopulateSyntaxNode(SyntaxNode node, SyntaxDocument doc)
    {
        base.PopulateSyntaxNode(node, doc);

        switch (node)
        {
            case TypeDeclSyntax ty:
                ApplyGoVisibility(ty, ty.Name);
                var rawTy = doc.Slice(ty.Span);
                if (rawTy.Contains(" struct", StringComparison.Ordinal) || rawTy.Contains("\tstruct", StringComparison.Ordinal))
                    ty.Kind = TypeSyntaxKind.Struct;
                else if (rawTy.Contains(" interface", StringComparison.Ordinal) || rawTy.Contains("\tinterface", StringComparison.Ordinal))
                    ty.Kind = TypeSyntaxKind.Interface;
                else
                    ty.Kind = TypeSyntaxKind.TypeAlias;
                break;

            case FunctionDeclSyntax fn:
                ApplyGoVisibility(fn, fn.Name);
                break;

            case MemberDeclSyntax mem:
                ApplyGoVisibility(mem, mem.Name);
                if (mem.Kind == MemberSyntaxKind.Constant)
                {
                    mem.Modifiers |= SyntaxModifiers.Static | SyntaxModifiers.Const;
                }
                break;

            case VariableDeclSyntax vd when !vd.IsDeclarator && !vd.HasName:
                var leftField = vd.GetChildForField("left");
                if (leftField is IdentifierExprSyntax singleLeftId)
                {
                    vd.NameSlice = new SourceSlice(singleLeftId.Span.StartByte, singleLeftId.Span.Length);
                }
                else if (leftField != null)
                {
                    var firstId = leftField.FirstChildOfType<IdentifierExprSyntax>();
                    if (firstId != null)
                        vd.NameSlice = new SourceSlice(firstId.Span.StartByte, firstId.Span.Length);
                }
                if (vd.HasName && vd.Parent is SyntaxDocument or NamespaceDeclSyntax)
                {
                    ApplyGoVisibility(vd, vd.Name);
                    vd.Modifiers |= SyntaxModifiers.Static;
                }
                break;

            case VariableDeclSyntax vd when vd.IsDeclarator && vd.HasName:
                ApplyGoVisibility(vd, vd.Name);
                if (vd.Parent?.Parent is SyntaxDocument or NamespaceDeclSyntax)
                {
                    vd.Modifiers |= SyntaxModifiers.Static;
                }
                break;

            case ParameterDeclSyntax param:
                var hasSymbolId = false;
                for (var i = 0; i < param.Children.Count; i++)
                {
                    if (param.Children[i] is IdentifierExprSyntax { Role: IdentifierRole.Symbol })
                    {
                        hasSymbolId = true;
                        break;
                    }
                }
                if (!hasSymbolId)
                {
                    param.NameSlice = default;
                }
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
                    callExpr.CallKind = CallSyntaxKind.Function;
                    callExpr.MethodNameSlice = new SourceSlice(fnNode.Span.StartByte, fnNode.Span.Length);
                }
                break;

            case MemberAccessExprSyntax memExpr:
                var objNode = memExpr.GetChildForField("operand");
                var propNode = memExpr.GetChildForField("field");
                if (objNode is ExprSyntax objExpr) memExpr.Object = objExpr;
                if (propNode != null) memExpr.MemberNameSlice = new SourceSlice(propNode.Span.StartByte, propNode.Span.Length);
                break;
        }
    }

    private static void ApplyGoVisibility(DeclarationSyntax decl, string name)
    {
        if (string.IsNullOrEmpty(name)) return;
        decl.Modifiers |= char.IsUpper(name[0]) ? SyntaxModifiers.Public : SyntaxModifiers.Internal;
    }
}

