using System.Text.RegularExpressions;
using CodeExplorer.Core.Parser.Canonical;

namespace CodeExplorer.Core.Analysis;

public record ProjectMatchCandidate(
    string ProjectId,
    string ProjectName,
    string? Path = null,
    string? GitRepo = null,
    bool IsLibrary = false)
{
    private (string Cand, string NormCand, string NormCandPluralTrimmed, string[] CandTokens)[]? _preparedVariants;

    internal (string Cand, string NormCand, string NormCandPluralTrimmed, string[] CandTokens)[] GetPreparedVariants() =>
        _preparedVariants ??= EndpointScoringEngine.BuildProjectVariants(ProjectName, Path, GitRepo);
}

public record EndpointMatchCandidate(
    string EndpointId,
    string RouteTemplate,
    string? HttpMethod = null,
    string? ParentProjectId = null,
    string? CanonicalRoute = null)
{
    private CanonicalRoute? _parsedCanonical;

    internal CanonicalRoute GetParsedCanonical() =>
        _parsedCanonical ??= RouteCanonicalParser.Parse(
            !string.IsNullOrEmpty(CanonicalRoute) ? CanonicalRoute : RouteTemplate,
            RouteDialect.Auto);
}

public record MatchResult(
    ProjectMatchCandidate? Project,
    EndpointMatchCandidate? Endpoint,
    double ProjectScore,
    double EndpointScore,
    bool IsInternal);

/// <summary>
/// Scores and matches service invocations (hosts, URLs, routes) against internal repository projects and exposed endpoints.
/// Uses tokenization, normalized edit distance (Levenshtein), and route template similarity.
/// </summary>
public static partial class EndpointScoringEngine
{
    private static readonly HashSet<string> PublicThirdPartyTlds = new(StringComparer.OrdinalIgnoreCase)
    {
        "com", "org", "net", "io", "dev", "ai", "app", "pro", "ru", "biz", "workers.dev", "pages.dev"
    };

    private static readonly HashSet<string> GenericHostPlaceholders = new(StringComparer.OrdinalIgnoreCase)
    {
        "*", "unknown-service", "httprequest", "pageurl", "string", "undefined", "null", "localhost", "127.0.0.1", "0.0.0.0",
        "127.0.0.1:*", "localhost:*",
        "prod", "production", "stage", "staging", "dev", "development", "test", "testing", "local", "environment", "env",
        "url", "http-call", "v1", "v2", "event", "response", "service", "api", "request", "worker", "workers",
        "action", "actions", "task", "tasks", "job", "jobs"
    };

    private static readonly string[] CommonPrefixes =
    [
        "internal-service-",
        "internal_service_",
        "integration-service-",
        "integration_service_",
        "backend-service-",
        "backend_service_",
        "core-service-",
        "core_service_",
        "service-",
        "service_",
        "svc-",
        "svc_",
        "app-",
        "app_",
        "id-",
        "id_"
    ];

    private static readonly string[] CommonSuffixes =
    [
        "-service",
        "_service",
        "service",
        "-svc",
        "_svc",
        "svc",
        "-app",
        "_app",
        "-cf-worker",
        "_cf_worker",
        "-worker",
        "_worker",
        "-workers",
        "_workers"
    ];

    [GeneratedRegex(@"^(https?://|grpc://)", RegexOptions.IgnoreCase)]
    private static partial Regex ProtocolRegex();

    [GeneratedRegex(@"^(environment\.|env\.|config\.|base_url_)", RegexOptions.IgnoreCase)]
    private static partial Regex EnvPrefixRegex();

    [GeneratedRegex(@"[-_.]")]
    private static partial Regex DelimiterRegex();

    /// <summary>
    /// Calculates matching confidence between a call target and a set of internal projects and endpoints.
    /// </summary>
    public static MatchResult MatchCall(
        string? hostOrUrl,
        string? route = null,
        string? httpMethod = null,
        IEnumerable<ProjectMatchCandidate>? projects = null,
        IEnumerable<EndpointMatchCandidate>? endpoints = null)
    {
        var (cleanHost, pathFromHost) = ExtractHostAndPath(hostOrUrl);
        var effectiveRoute = !string.IsNullOrEmpty(route) ? route : pathFromHost;

        ProjectMatchCandidate? bestProject = null;
        var bestProjScore = 0.0;

        if (projects != null && !string.IsNullOrWhiteSpace(cleanHost) && !GenericHostPlaceholders.Contains(cleanHost) &&
            TryPrepareHostQuery(cleanHost, out var hostQuery))
        {
            foreach (var proj in projects)
            {
                var score = ScorePreparedProjectMatch(in hostQuery, proj);
                if (score > bestProjScore)
                {
                    bestProjScore = score;
                    bestProject = proj;
                }
            }
        }

        EndpointMatchCandidate? bestEndpoint = null;
        var bestEpScore = 0.0;

        if (endpoints != null && !string.IsNullOrWhiteSpace(effectiveRoute))
        {
            var callCanonical = RouteCanonicalParser.Parse(effectiveRoute, RouteDialect.OutboundClient);
            foreach (var ep in endpoints)
            {
                // If a project is matched with high confidence, prefer endpoints of that project
                var projectBias = (bestProject != null && ep.ParentProjectId == bestProject.ProjectId) ? 20.0 : 0.0;
                var score = ScoreEndpointMatch(callCanonical, httpMethod, ep) + projectBias;
                if (score > bestEpScore)
                {
                    bestEpScore = score;
                    bestEndpoint = ep;
                }
            }
        }

        // If an endpoint matched with high confidence, infer the owning project if not already resolved
        if (bestProject == null && bestEndpoint != null && projects != null && bestEpScore >= 50.0)
        {
            bestProject = projects.FirstOrDefault(p => p.ProjectId == bestEndpoint.ParentProjectId);
            if (bestProject != null && bestProjScore == 0.0)
            {
                bestProjScore = Math.Min(100.0, bestEpScore);
            }
        }

        // Confidence threshold: Score >= 40 indicates high confidence internal project match
        var isInternal = bestProjScore >= 40.0 || bestEpScore >= 50.0;

        return new MatchResult(bestProject, bestEndpoint, bestProjScore, bestEpScore, isInternal);
    }

    /// <summary>
    /// Checks whether the target URL or path is a relative path or local route without remote host/scheme.
    /// </summary>
    public static bool IsRelativeOrInternalPath(string? hostOrUrl)
    {
        if (string.IsNullOrWhiteSpace(hostOrUrl)) return false;
        var s = hostOrUrl.Trim();
        return s.StartsWith('/') && !s.StartsWith("//");
    }

    /// <summary>
    /// Determines whether a call or candidate service matches an internal endpoint with confidence >= 50.0.
    /// </summary>
    public static bool IsInternalEndpointMatch(
        string? pathOrRoute,
        string? httpMethod,
        IEnumerable<EndpointMatchCandidate> endpoints,
        out EndpointMatchCandidate? matchedEndpoint,
        out double score)
    {
        matchedEndpoint = null;
        score = 0.0;
        if (string.IsNullOrWhiteSpace(pathOrRoute) || endpoints == null) return false;

        var callCanonical = RouteCanonicalParser.Parse(pathOrRoute, RouteDialect.OutboundClient);
        foreach (var ep in endpoints)
        {
            var s = ScoreEndpointMatch(callCanonical, httpMethod, ep);
            if (s > score)
            {
                score = s;
                matchedEndpoint = ep;
            }
        }

        return score >= 50.0;
    }

    private static readonly char[] HostTokenDelimiters = ['-', '_', '.'];
    private static readonly char[] CandTokenDelimiters = ['-', '_', '.', '/', '\\'];

    internal static (string Cand, string NormCand, string NormCandPluralTrimmed, string[] CandTokens)[] BuildProjectVariants(
        string projectName,
        string? path,
        string? gitRepo)
    {
        var pName = projectName.Trim().ToLowerInvariant();
        var pFolder = !string.IsNullOrEmpty(path)
            ? Path.GetFileName(path.TrimEnd('/', '\\')).ToLowerInvariant()
            : "";
        var repo = !string.IsNullOrEmpty(gitRepo) ? gitRepo.Trim().ToLowerInvariant() : "";

        var rawList = new List<string>(5) { pName, pFolder };
        if (!string.IsNullOrEmpty(repo) && !rawList.Contains(repo)) rawList.Add(repo);

        var strippedName = StripCommonAffixes(pName);
        if (!string.IsNullOrEmpty(strippedName) && !rawList.Contains(strippedName)) rawList.Add(strippedName);
        var strippedFolder = StripCommonAffixes(pFolder);
        if (!string.IsNullOrEmpty(strippedFolder) && !rawList.Contains(strippedFolder)) rawList.Add(strippedFolder);

        var variants = new List<(string Cand, string NormCand, string NormCandPluralTrimmed, string[] CandTokens)>(rawList.Count);
        for (var i = 0; i < rawList.Count; i++)
        {
            var c = rawList[i];
            if (string.IsNullOrEmpty(c)) continue;
            var norm = NormalizeAlphanumeric(c);
            variants.Add((c, norm, norm.TrimEnd('s'), c.Split(CandTokenDelimiters, StringSplitOptions.RemoveEmptyEntries)));
        }
        return [.. variants];
    }

    private readonly record struct PreparedHostQuery(
        string CleanHost,
        string PrimaryHostToken,
        string NormHost,
        string NormHostPluralTrimmed,
        bool IsPublicTld);

    private static bool TryPrepareHostQuery(string host, out PreparedHostQuery prepared)
    {
        prepared = default;
        if (string.IsNullOrWhiteSpace(host)) return false;

        var cleanHost = EnvPrefixRegex().Replace(host.Trim().ToLowerInvariant(), "");
        if (GenericHostPlaceholders.Contains(cleanHost) || cleanHost.StartsWith('/'))
        {
            return false;
        }

        var hostSegments = cleanHost.Split('.', StringSplitOptions.RemoveEmptyEntries);
        var primaryHostToken = hostSegments.Length > 0 ? hostSegments[0] : cleanHost;
        if (GenericHostPlaceholders.Contains(primaryHostToken))
        {
            return false;
        }

        var isPublicTld = hostSegments.Length > 1 &&
            (PublicThirdPartyTlds.Contains(hostSegments[^1]) ||
             EndsWithPublicThirdPartyTld(cleanHost));

        var normHost = NormalizeAlphanumeric(primaryHostToken);
        prepared = new PreparedHostQuery(cleanHost, primaryHostToken, normHost, normHost.TrimEnd('s'), isPublicTld);
        return true;
    }

    /// <summary>
    /// Scores candidate project against target host string.
    /// </summary>
    public static double ScoreProjectMatch(string host, ProjectMatchCandidate project) =>
        TryPrepareHostQuery(host, out var query) ? ScorePreparedProjectMatch(in query, project) : 0.0;

    private static double ScorePreparedProjectMatch(in PreparedHostQuery q, ProjectMatchCandidate project)
    {
        var cleanHost = q.CleanHost;
        var primaryHostToken = q.PrimaryHostToken;
        var isPublicTld = q.IsPublicTld;
        var normHost = q.NormHost;
        var normHostPluralTrimmed = q.NormHostPluralTrimmed;
        string[]? lazyHostTokens = null;

        var variants = project.GetPreparedVariants();
        var maxScore = 0.0;

        for (var v = 0; v < variants.Length; v++)
        {
            var (cand, normCand, normCandPluralTrimmed, candTokens) = variants[v];

            // 1. Exact match on raw string
            if (cand == primaryHostToken || cand == cleanHost)
            {
                maxScore = Math.Max(maxScore, 100.0);
                continue;
            }

            // 2. Exact match on normalized alphanumeric
            if (normCand == normHost || normCandPluralTrimmed == normHostPluralTrimmed)
            {
                maxScore = Math.Max(maxScore, 90.0);
                continue;
            }

            // 3. Substring containment with token boundary verification (e.g. "traffic-types" in "internal-service-traffic-types")
            // Short host tokens (< 4 chars) MUST NOT match via loose substring containment (e.g. "rtb", "app", "api", "cf")
            if (normHost.Length >= 4 && (normCand.Contains(normHost, StringComparison.Ordinal) || (normCand.Length >= 4 && normHost.Contains(normCand, StringComparison.Ordinal))))
            {
                var hasTokenMatch = false;
                if (normHost.Length <= normCand.Length)
                {
                    hasTokenMatch = normCand.StartsWith(normHost, StringComparison.Ordinal) ||
                                    normCand.EndsWith(normHost, StringComparison.Ordinal) ||
                                    ContainsNormalizedToken(candTokens, primaryHostToken, normHost);
                }
                else
                {
                    lazyHostTokens ??= primaryHostToken.Split(HostTokenDelimiters, StringSplitOptions.RemoveEmptyEntries);
                    hasTokenMatch = normHost.StartsWith(normCand, StringComparison.Ordinal) ||
                                    normHost.EndsWith(normCand, StringComparison.Ordinal) ||
                                    ContainsNormalizedToken(lazyHostTokens, cand, normCand);
                }

                if (hasTokenMatch)
                {
                    var overlapRatio = (double)Math.Min(normCand.Length, normHost.Length) / Math.Max(normCand.Length, normHost.Length);
                    if (overlapRatio >= 0.5)
                    {
                        var subScore = 50.0 + (overlapRatio * 30.0);
                        maxScore = Math.Max(maxScore, subScore);
                        continue;
                    }
                }
            }

            // 4. Normalized Levenshtein distance on clean tokens (similarity >= 0.75 requires dist * 4 <= maxLen, and |lenA - lenB| <= dist)
            if (normHost.Length >= 4 && normCand.Length >= 4)
            {
                var maxLen = Math.Max(normHost.Length, normCand.Length);
                if (Math.Abs(normHost.Length - normCand.Length) * 4 <= maxLen)
                {
                    var dist = LevenshteinDistance(normHost, normCand);
                    var similarity = 1.0 - ((double)dist / maxLen);
                    if (similarity >= 0.75)
                    {
                        var levScore = 40.0 + (similarity * 40.0);
                        maxScore = Math.Max(maxScore, levScore);
                    }
                }
            }
        }

        // Penalty for public domains when confidence is weak or only matched partially
        if (isPublicTld && maxScore < 80.0)
        {
            maxScore -= 50.0;
        }

        // Library penalty: standalone executable services should take precedence over class libraries
        if (project.IsLibrary)
        {
            maxScore -= 15.0;
        }

        return Math.Max(0.0, maxScore);
    }

    /// <summary>
    /// Scores candidate endpoint against route and HTTP method using canonical route parsing and parameter type compatibility.
    /// </summary>
    public static double ScoreEndpointMatch(string route, string? httpMethod, EndpointMatchCandidate endpoint)
    {
        if (string.IsNullOrWhiteSpace(route) || string.IsNullOrWhiteSpace(endpoint.RouteTemplate))
            return 0.0;

        var callCanonical = RouteCanonicalParser.Parse(route, RouteDialect.OutboundClient);
        return ScoreEndpointMatch(callCanonical, httpMethod, endpoint);
    }

    public static double ScoreEndpointMatch(CanonicalRoute callCanonical, string? httpMethod, EndpointMatchCandidate endpoint)
    {
        if (string.IsNullOrWhiteSpace(endpoint.RouteTemplate))
            return 0.0;

        var epCanonical = endpoint.GetParsedCanonical();

        var callSegs = callCanonical.Segments;
        var epSegs = epCanonical.Segments;

        if (callSegs.Count == 0 || epSegs.Count == 0) return 0.0;

        var matchCount = 0;
        var typeBonus = 0.0;
        var minLen = Math.Min(callSegs.Count, epSegs.Count);

        for (var i = 0; i < minLen; i++)
        {
            var cSeg = callSegs[i];
            var eSeg = epSegs[i];

            if (cSeg.IsParameter && eSeg.IsParameter)
            {
                if (!RouteCanonicalParser.AreTypesCompatible(cSeg.ParamType, eSeg.ParamType))
                {
                    return 0.0;
                }
                matchCount++;
                if (cSeg.ParamType != RouteParamType.Any && cSeg.ParamType == eSeg.ParamType)
                {
                    typeBonus += 5.0;
                }
            }
            else if (eSeg.IsParameter && !cSeg.IsParameter)
            {
                if (eSeg.ParamType is not (RouteParamType.Any or RouteParamType.String or RouteParamType.WildcardPath))
                {
                    return 0.0;
                }
                matchCount++;
            }
            else if (cSeg.IsParameter && !eSeg.IsParameter)
            {
                matchCount++;
            }
            else if (string.Equals(cSeg.Text, eSeg.Text, StringComparison.OrdinalIgnoreCase))
            {
                matchCount++;
            }
        }

        var jaccard = (double)matchCount / (callSegs.Count + epSegs.Count - matchCount);
        var score = (jaccard * 60.0) + typeBonus;

        if (string.Equals(callCanonical.CanonicalTemplate, epCanonical.CanonicalTemplate, StringComparison.OrdinalIgnoreCase))
        {
            score = 70.0 + typeBonus;
        }

        // HTTP method match bonus
        if (!string.IsNullOrEmpty(httpMethod) && !string.IsNullOrEmpty(endpoint.HttpMethod))
        {
            if (string.Equals(httpMethod, endpoint.HttpMethod, StringComparison.OrdinalIgnoreCase))
            {
                score += 20.0;
            }
            else
            {
                score -= 20.0;
            }
        }

        return Math.Max(0.0, score);
    }

    public static (string CleanHost, string? Path) ExtractHostAndPath(string? hostOrUrl)
    {
        if (string.IsNullOrWhiteSpace(hostOrUrl)) return (string.Empty, null);

        var s = hostOrUrl.Trim();
        s = ProtocolRegex().Replace(s, "");

        var slashIdx = s.IndexOf('/');
        string host;
        string? path = null;

        if (slashIdx >= 0)
        {
            host = s[..slashIdx];
            path = s[slashIdx..];
        }
        else
        {
            host = s;
        }

        var colonIdx = host.IndexOf(':');
        if (colonIdx >= 0)
        {
            host = host[..colonIdx];
        }

        return (host.Trim(), path);
    }

    public static string NormalizeAlphanumeric(string s)
    {
        if (string.IsNullOrEmpty(s)) return string.Empty;
        return DelimiterRegex().Replace(s.ToLowerInvariant(), "");
    }

    public static string StripCommonAffixes(string name)
    {
        if (string.IsNullOrWhiteSpace(name)) return string.Empty;

        var lower = name.ToLowerInvariant();
        foreach (var pre in CommonPrefixes)
        {
            if (lower.StartsWith(pre))
            {
                lower = lower[pre.Length..];
                break;
            }
        }

        foreach (var suf in CommonSuffixes)
        {
            if (lower.EndsWith(suf))
            {
                lower = lower[..^suf.Length];
                break;
            }
        }

        return lower.Trim('-', '_');
    }

    private static bool EndsWithPublicThirdPartyTld(string cleanHost) =>
        cleanHost.EndsWith(".workers.dev", StringComparison.OrdinalIgnoreCase) ||
        cleanHost.EndsWith(".pages.dev", StringComparison.OrdinalIgnoreCase);

    private static bool ContainsNormalizedToken(string[] tokens, string exactToken, string normTarget)
    {
        for (var i = 0; i < tokens.Length; i++)
        {
            var t = tokens[i];
            if (t == exactToken || NormalizeAlphanumeric(t) == normTarget)
            {
                return true;
            }
        }
        return false;
    }

    public static int LevenshteinDistance(string s, string t)
    {
        if (string.IsNullOrEmpty(s)) return t?.Length ?? 0;
        if (string.IsNullOrEmpty(t)) return s.Length;
        if (s == t) return 0;

        if (s.Length > t.Length)
        {
            (s, t) = (t, s);
        }

        var m = s.Length;
        var n = t.Length;
        const int maxStackLen = 256;
        Span<int> row = m + 1 <= maxStackLen ? stackalloc int[m + 1] : new int[m + 1];

        for (var i = 0; i <= m; i++)
        {
            row[i] = i;
        }

        for (var j = 1; j <= n; j++)
        {
            var prevDiag = row[0];
            row[0] = j;
            var tj = t[j - 1];

            for (var i = 1; i <= m; i++)
            {
                var old = row[i];
                var cost = s[i - 1] == tj ? 0 : 1;
                var del = row[i] + 1;
                var ins = row[i - 1] + 1;
                var sub = prevDiag + cost;
                row[i] = Math.Min(Math.Min(del, ins), sub);
                prevDiag = old;
            }
        }

        return row[m];
    }
}
