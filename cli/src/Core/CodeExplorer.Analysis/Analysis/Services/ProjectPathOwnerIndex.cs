using CodeExplorer.Core.Protocol;

namespace CodeExplorer.Core.Analysis;

internal sealed class ProjectPathOwnerIndex
{
    private const string PropPath = "path";
    private const string RootDot = ".";
    private const string LegacyFileMarker = ":file:";
    private const string LegacySymbolMarker = ":symbol:";
    private const string LegacyProjectMarker = ":project:";

    private readonly Dictionary<string, GraphNodeDto> _byExactId = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, GraphNodeDto> _byColonPrefix = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, GraphNodeDto> _byNormPath = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, (GraphNodeDto Node, int Order)> _byProjectName = new(StringComparer.OrdinalIgnoreCase);
    private readonly GraphNodeDto? _rootProject;
    private readonly bool _isEmpty;

    public ProjectPathOwnerIndex(IReadOnlyList<GraphNodeDto> projects)
    {
        _isEmpty = projects.Count == 0;
        for (var i = 0; i < projects.Count; i++)
        {
            var p = projects[i];
            if (string.IsNullOrEmpty(p.Id)) continue;

            _byExactId.TryAdd(p.Id, p);
            var trimId = p.Id.TrimEnd(':');
            if (!string.IsNullOrEmpty(trimId))
            {
                _byExactId.TryAdd(trimId, p);
                _byColonPrefix.TryAdd(trimId, p);
            }

            var pPath = NormalizeRelPath(p.FilePath ?? p.Properties?.GetValueOrDefault(PropPath));
            if (string.IsNullOrEmpty(pPath) || pPath == RootDot)
            {
                _rootProject ??= p;
            }
            else
            {
                _byNormPath.TryAdd(pPath, p);
            }

            if (!string.IsNullOrEmpty(p.Name) && p.Name.Length > 2)
            {
                _byProjectName.TryAdd(p.Name, (p, i));
            }
        }
    }

    public GraphNodeDto? FindOwner(string? sourceId)
    {
        if (_isEmpty || string.IsNullOrEmpty(sourceId) || Urn.IsExternalOrPackageId(sourceId))
        {
            return null;
        }

        if (_byExactId.TryGetValue(sourceId, out var direct))
        {
            return direct;
        }

        var colonMatch = FindByColonPrefix(sourceId);
        if (colonMatch != null)
        {
            return colonMatch;
        }

        if (!TryExtractComparablePath(sourceId, out var normFilePath, out var isKnownFileOrSymbolUrn))
        {
            return null;
        }

        var pathMatch = FindLongestPathMatch(normFilePath);
        if (pathMatch != null)
        {
            return pathMatch;
        }

        var segmentMatch = FindByNameSegment(normFilePath);
        if (segmentMatch != null)
        {
            return segmentMatch;
        }

        if (_rootProject != null && isKnownFileOrSymbolUrn && !normFilePath.Contains(':'))
        {
            return _rootProject;
        }

        return null;
    }

    public static Dictionary<string, string> BuildCandidatePathMap(IReadOnlyList<ProjectMatchCandidate> candidates)
    {
        var map = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        for (var i = 0; i < candidates.Count; i++)
        {
            var c = candidates[i];
            var norm = NormalizeRelPath(c.Path);
            if (!string.IsNullOrEmpty(norm) && norm != RootDot)
            {
                map.TryAdd(norm, c.ProjectId);
            }
        }
        return map;
    }

    public static string? FindCandidateOwnerId(string? rawEndpointPath, Dictionary<string, string> candidateByPath)
    {
        if (string.IsNullOrEmpty(rawEndpointPath) || candidateByPath.Count == 0)
        {
            return null;
        }

        var norm = NormalizeRelPath(rawEndpointPath);
        if (string.IsNullOrEmpty(norm)) return null;
        if (candidateByPath.TryGetValue(norm, out var exact)) return exact;

        var idx = norm.LastIndexOf('/');
        while (idx > 0)
        {
            if (candidateByPath.TryGetValue(norm[..idx], out var parentMatch))
            {
                return parentMatch;
            }
            idx = norm.LastIndexOf('/', idx - 1);
        }

        return null;
    }

    private GraphNodeDto? FindByColonPrefix(string sourceId)
    {
        var searchFrom = 0;
        GraphNodeDto? best = null;
        while (searchFrom < sourceId.Length)
        {
            var colonIdx = sourceId.IndexOf(':', searchFrom);
            if (colonIdx <= 0) break;
            if (_byColonPrefix.TryGetValue(sourceId[..colonIdx], out var candidate))
            {
                best = candidate;
            }
            searchFrom = colonIdx + 1;
        }

        return best;
    }

    private GraphNodeDto? FindLongestPathMatch(string normFilePath)
    {
        if (string.IsNullOrEmpty(normFilePath)) return null;
        if (_byNormPath.TryGetValue(normFilePath, out var exact)) return exact;

        var slashIdx = normFilePath.LastIndexOf('/');
        while (slashIdx > 0)
        {
            if (_byNormPath.TryGetValue(normFilePath[..slashIdx], out var match))
            {
                return match;
            }
            slashIdx = normFilePath.LastIndexOf('/', slashIdx - 1);
        }

        return null;
    }

    private GraphNodeDto? FindByNameSegment(string normFilePath)
    {
        if (_byProjectName.Count == 0 || string.IsNullOrEmpty(normFilePath)) return null;

        GraphNodeDto? bestNode = null;
        var bestOrder = int.MaxValue;
        var start = 0;
        while (start < normFilePath.Length)
        {
            var slashIdx = normFilePath.IndexOf('/', start);
            if (slashIdx < 0)
            {
                break;
            }

            if (slashIdx > start)
            {
                var segment = normFilePath[start..slashIdx];
                if (_byProjectName.TryGetValue(segment, out var entry) && entry.Order < bestOrder)
                {
                    bestOrder = entry.Order;
                    bestNode = entry.Node;
                }
            }

            start = slashIdx + 1;
        }

        return bestNode;
    }

    private static bool TryExtractComparablePath(string sourceId, out string normFilePath, out bool isKnownFileOrSymbolUrn)
    {
        var filePath = sourceId;
        isKnownFileOrSymbolUrn = false;

        if (Urn.TryParse(sourceId, out var urn) && !string.IsNullOrEmpty(urn.Path))
        {
            var domain = (urn.Domain ?? string.Empty).ToLowerInvariant();
            isKnownFileOrSymbolUrn = domain is "file" or "f" or "folder" or "dir" or
                                               "symbol" or "sym" or "type" or "function" or "fn" or "method" or "m" or
                                               "endpoint" or "ep" or "entrypoint" or "entry" or
                                               "project" or "p";
            if (!isKnownFileOrSymbolUrn)
            {
                normFilePath = string.Empty;
                return false;
            }
            filePath = urn.Path;
        }
        else if (TrySliceAfterMarker(filePath, $":{OntologyConstants.IdPrefixes.File}:", LegacyFileMarker, out var slicedFile) ||
                 TrySliceAfterMarker(filePath, $":{OntologyConstants.IdPrefixes.Symbol}:", LegacySymbolMarker, out slicedFile) ||
                 TrySliceAfterMarker(filePath, $":{OntologyConstants.IdPrefixes.Project}:", LegacyProjectMarker, out slicedFile))
        {
            isKnownFileOrSymbolUrn = true;
            filePath = slicedFile;
        }

        normFilePath = filePath.Replace('\\', '/').TrimStart('/');
        return true;
    }

    private static bool TrySliceAfterMarker(string input, string primaryMarker, string fallbackMarker, out string rest)
    {
        var idx = input.IndexOf(primaryMarker, StringComparison.OrdinalIgnoreCase);
        if (idx >= 0)
        {
            rest = input[(idx + primaryMarker.Length)..];
            return true;
        }

        idx = input.IndexOf(fallbackMarker, StringComparison.OrdinalIgnoreCase);
        if (idx >= 0)
        {
            rest = input[(idx + fallbackMarker.Length)..];
            return true;
        }

        rest = string.Empty;
        return false;
    }

    private static string NormalizeRelPath(string? rawPath) =>
        string.IsNullOrEmpty(rawPath)
            ? string.Empty
            : rawPath.Replace('\\', '/').Trim('/');
}
