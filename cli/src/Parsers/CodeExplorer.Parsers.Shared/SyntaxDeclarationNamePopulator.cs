namespace CodeExplorer.Core.Parser.Syntax;

/// <summary>
/// Resolves declaration header names (including accessor keyword extraction) for <see cref="DeclarationSyntax"/> nodes.
/// </summary>
internal static class SyntaxDeclarationNamePopulator
{
    public static void PopulateDeclarationHeader(DeclarationSyntax decl, SyntaxDocument doc)
    {
        if (!decl.HasName)
        {
            if (decl is FunctionDeclSyntax { Kind: FunctionSyntaxKind.Accessor })
            {
                var accessorSlice = TryFindAccessorKeywordSlice(decl.Span, doc);
                if (!accessorSlice.IsEmpty)
                {
                    decl.NameSlice = accessorSlice;
                }
            }
            else
            {
                var nameChild = decl.GetChildForField(SyntaxFields.Name);
                if (nameChild == null && decl is not VariableDeclSyntax { IsDeclarator: false })
                {
                    var fallbackId = decl.FirstChildOfType<IdentifierExprSyntax>();
                    if (fallbackId != null &&
                        (decl is not VariableDeclSyntax ||
                         (decl.Children.Count > 0 && ReferenceEquals(decl.Children[0], fallbackId))))
                    {
                        nameChild = fallbackId;
                    }
                }

                if (nameChild != null)
                {
                    decl.NameSlice = new SourceSlice(nameChild.Span.StartByte, nameChild.Span.Length);
                }
                else if (decl is ParameterDeclSyntax && decl.Children.Count == 0 && !decl.Span.IsEmpty)
                {
                    var rawSpan = doc.Slice(decl.Span);
                    var trimmedLen = rawSpan.Length;
                    while (trimmedLen > 0 && rawSpan[trimmedLen - 1] is ';' or ' ' or '\t' or '\r' or '\n')
                    {
                        trimmedLen--;
                    }
                    decl.NameSlice = new SourceSlice(decl.Span.StartByte, trimmedLen);
                }
            }
        }

        if (decl is NamespaceDeclSyntax ns && ns.HasName && string.IsNullOrEmpty(doc.PackageOrNamespace))
        {
            doc.PackageOrNamespace = ns.Name;
        }

        if (decl is not AnnotationSyntax)
        {
            decl.Annotations = SyntaxAnnotationPopulator.ExtractAnnotations(decl);
        }
    }

    private static SourceSlice TryFindAccessorKeywordSlice(TextSpan span, SyntaxDocument doc)
    {
        if (span.IsEmpty)
        {
            return default;
        }
        var text = doc.Slice(span);
        var i = 0;
        var bracketDepth = 0;
        while (i < text.Length)
        {
            var ch = text[i];
            if (ch == '[')
            {
                bracketDepth++;
                i++;
                continue;
            }
            if (ch == ']' && bracketDepth > 0)
            {
                bracketDepth--;
                i++;
                continue;
            }
            if (bracketDepth == 0 && char.IsLetter(ch))
            {
                var start = i;
                while (i < text.Length && char.IsLetterOrDigit(text[i]))
                {
                    i++;
                }
                var word = text[start..i];
                if (word is "get" or "set" or "init" or "add" or "remove")
                {
                    return new SourceSlice(span.StartByte + start, i - start);
                }
                continue;
            }
            if (bracketDepth == 0 && ch is '{' or ';' or '=')
            {
                break;
            }
            i++;
        }
        return default;
    }
}
