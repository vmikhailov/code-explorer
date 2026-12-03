using System.Text.RegularExpressions;

namespace CodeExplorer.Parsers.Python;

internal static class PyProjectTomlDependencyExtractor
{
    private const string PipEcosystem = "pip";
    private const string UnknownVersion = "unknown";
    private const string SectionProject = "[project]";
    private const string SectionOptionalDeps = "[project.optional-dependencies]";
    private const string SectionDependencyGroups = "[dependency-groups]";
    private const string SectionPoetryDeps = "[tool.poetry.dependencies]";
    private const string SectionProjectDepsLegacy = "[project.dependencies]";
    private const string PoetryGroupPrefix = "[tool.poetry.group.";
    private const string PoetryDepsSuffix = ".dependencies]";
    private const char EqualsChar = '=';
    private const char CloseBracketChar = ']';

    private static readonly Regex Pep508SpecRegex = new(
        @"^([A-Za-z0-9][A-Za-z0-9._\-\[\]]*)\s*(.*)$",
        RegexOptions.Compiled);

    private static readonly Regex InlineVersionFieldRegex = new(
        @"version\s*=\s*['""]([^'""]+)['""]",
        RegexOptions.Compiled);

    public static void ExtractDependencies(string pyProjectText, List<ProducedPackageInfo> destination)
    {
        if (string.IsNullOrWhiteSpace(pyProjectText)) return;

        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        for (var i = 0; i < destination.Count; i++)
        {
            seen.Add(destination[i].Name);
        }

        var currentSection = string.Empty;
        var inArrayValue = false;

        foreach (var rawLine in pyProjectText.AsSpan().EnumerateLines())
        {
            var line = StripTomlCommentOutsideQuotes(rawLine).Trim();
            if (line.IsEmpty) continue;

            if (!inArrayValue && line[0] == '[' && line[^1] == ']')
            {
                currentSection = line.ToString().ToLowerInvariant();
                continue;
            }

            if (inArrayValue)
            {
                ParseQuotedArrayItems(line, destination, seen);
                if (ContainsUnquotedCloseBracket(line))
                {
                    inArrayValue = false;
                }
                continue;
            }

            if (currentSection == SectionProject)
            {
                var eqIdx = IndexOfUnquotedEquals(line);
                if (eqIdx > 0)
                {
                    var key = line[..eqIdx].Trim();
                    var rhs = line[(eqIdx + 1)..].Trim();
                    if (key.Equals("dependencies", StringComparison.OrdinalIgnoreCase) && rhs.StartsWith("[", StringComparison.Ordinal))
                    {
                        ParseQuotedArrayItems(rhs[1..], destination, seen);
                        if (!ContainsUnquotedCloseBracket(rhs))
                        {
                            inArrayValue = true;
                        }
                    }
                }
                continue;
            }

            if (currentSection is SectionOptionalDeps or SectionDependencyGroups)
            {
                var eqIdx = IndexOfUnquotedEquals(line);
                if (eqIdx > 0)
                {
                    var rhs = line[(eqIdx + 1)..].Trim();
                    if (rhs.StartsWith("[", StringComparison.Ordinal))
                    {
                        ParseQuotedArrayItems(rhs[1..], destination, seen);
                        if (!ContainsUnquotedCloseBracket(rhs))
                        {
                            inArrayValue = true;
                        }
                    }
                }
                continue;
            }

            if (IsKeyValueDependencySection(currentSection))
            {
                ParseKeyValueDependencyLine(line, destination, seen);
            }
        }
    }

    private static bool IsKeyValueDependencySection(string section) =>
        section is SectionPoetryDeps or SectionProjectDepsLegacy ||
        (section.StartsWith(PoetryGroupPrefix, StringComparison.Ordinal) &&
         section.EndsWith(PoetryDepsSuffix, StringComparison.Ordinal));

    private static void ParseKeyValueDependencyLine(
        ReadOnlySpan<char> line,
        List<ProducedPackageInfo> destination,
        HashSet<string> seen)
    {
        var eqIdx = IndexOfUnquotedEquals(line);
        if (eqIdx <= 0) return;

        var rawKey = line[..eqIdx].Trim().Trim("\"'");
        if (rawKey.IsEmpty || rawKey.Equals("python", StringComparison.OrdinalIgnoreCase))
        {
            return;
        }

        var name = rawKey.ToString();
        var rhs = line[(eqIdx + 1)..].Trim().ToString();
        var version = UnknownVersion;

        if (rhs.StartsWith('{'))
        {
            var m = InlineVersionFieldRegex.Match(rhs);
            if (m.Success)
            {
                version = m.Groups[1].Value;
            }
        }
        else
        {
            var trimmedRhs = rhs.Trim(' ', '"', '\'');
            if (!string.IsNullOrEmpty(trimmedRhs))
            {
                version = trimmedRhs;
            }
        }

        if (seen.Add(name))
        {
            destination.Add(new ProducedPackageInfo(name, version, PipEcosystem));
        }
    }

    private static void ParseQuotedArrayItems(
        ReadOnlySpan<char> span,
        List<ProducedPackageInfo> destination,
        HashSet<string> seen)
    {
        var i = 0;
        while (i < span.Length)
        {
            var ch = span[i];
            if (ch == ']')
            {
                return;
            }

            if (ch is '"' or '\'')
            {
                var quote = ch;
                var start = i + 1;
                i++;
                while (i < span.Length && span[i] != quote)
                {
                    if (span[i] == '\\' && i + 1 < span.Length)
                    {
                        i += 2;
                        continue;
                    }
                    i++;
                }

                var itemSpan = span[start..Math.Min(i, span.Length)];
                AddPep508Requirement(itemSpan, destination, seen);
            }

            i++;
        }
    }

    private static void AddPep508Requirement(
        ReadOnlySpan<char> rawSpec,
        List<ProducedPackageInfo> destination,
        HashSet<string> seen)
    {
        var spec = rawSpec.Trim();
        if (spec.IsEmpty) return;

        var semiIdx = spec.IndexOf(';');
        if (semiIdx >= 0)
        {
            spec = spec[..semiIdx].Trim();
        }
        if (spec.IsEmpty) return;

        var match = Pep508SpecRegex.Match(spec.ToString());
        if (!match.Success) return;

        var name = match.Groups[1].Value.Trim();
        if (string.IsNullOrEmpty(name) || name.Equals("python", StringComparison.OrdinalIgnoreCase))
        {
            return;
        }

        var versionPart = match.Groups[2].Value.Trim();
        var version = string.IsNullOrEmpty(versionPart) ? UnknownVersion : versionPart;
        if (seen.Add(name))
        {
            destination.Add(new ProducedPackageInfo(name, version, PipEcosystem));
        }
    }

    private static ReadOnlySpan<char> StripTomlCommentOutsideQuotes(ReadOnlySpan<char> line)
    {
        char activeQuote = '\0';
        for (var i = 0; i < line.Length; i++)
        {
            var c = line[i];
            if (activeQuote != '\0')
            {
                if (c == '\\' && i + 1 < line.Length)
                {
                    i++;
                    continue;
                }
                if (c == activeQuote)
                {
                    activeQuote = '\0';
                }
                continue;
            }

            if (c is '"' or '\'')
            {
                activeQuote = c;
            }
            else if (c == '#')
            {
                return line[..i];
            }
        }

        return line;
    }

    private static int IndexOfUnquotedEquals(ReadOnlySpan<char> span)
    {
        char activeQuote = '\0';
        for (var i = 0; i < span.Length; i++)
        {
            var c = span[i];
            if (activeQuote != '\0')
            {
                if (c == '\\' && i + 1 < span.Length)
                {
                    i++;
                    continue;
                }
                if (c == activeQuote) activeQuote = '\0';
                continue;
            }

            if (c is '"' or '\'') activeQuote = c;
            else if (c == EqualsChar) return i;
        }

        return -1;
    }

    private static bool ContainsUnquotedCloseBracket(ReadOnlySpan<char> span)
    {
        char activeQuote = '\0';
        for (var i = 0; i < span.Length; i++)
        {
            var c = span[i];
            if (activeQuote != '\0')
            {
                if (c == '\\' && i + 1 < span.Length)
                {
                    i++;
                    continue;
                }
                if (c == activeQuote) activeQuote = '\0';
                continue;
            }

            if (c is '"' or '\'') activeQuote = c;
            else if (c == CloseBracketChar) return true;
        }

        return false;
    }
}
