using System.Diagnostics;

namespace CodeExplorer.Core.Analysis.Subgraph;

internal static class WorkspaceCoarsener
{
    private const string ColId = "id";
    private const string ColName = "name";
    private const string ColPath = "path";
    private const string ColLang = "lang";
    private const string ColRole = "role";
    private const string ColIsLib = "is_lib";
    private const string ColIsTest = "is_test";
    private const string ColFrom = "src";
    private const string ColTo = "dst";
    private const string ColDep = "dep";
    private const string ColReason = "reason";
    private const string ColPkg = "pkg";
    private const string ColTopic = "topic";
    private const string ColTable = "tbl";
    private const string ColRoute = "route";
    private const string RepoUnitPrefix = "repo:";
    private const string SliceUnitPrefix = "slice:";
    private const string ProjUnitPrefix = "proj:";
    private const string RoleLibrary = "Library";
    private const string UnknownLanguage = "unknown";
    private const string DefaultServiceCallLabel = "service_call";
    private const string SlashSep = "/";
    private const int MinProjectsForSliceCoarsening = 16;

    private static readonly HashSet<string> LayerSliceSuffixes = new(StringComparer.OrdinalIgnoreCase)
    {
        "api", "web", "webapi", "domain", "application", "infrastructure", "persistence",
        "data", "contracts", "contract", "client", "worker", "grpc", "models", "dto", "dtos", "host"
    };

    private static readonly HashSet<string> SharedStemStopWords = new(StringComparer.OrdinalIgnoreCase)
    {
        "common", "commons", "shared", "buildingblocks", "framework", "foundation", "platform", "sdk"
    };

    private const string QueryProjects =
        "MATCH (p:Project) RETURN p.id AS id, coalesce(p.name, '') AS name, coalesce(p.path, '') AS path, coalesce(p.language, '') AS lang, coalesce(p.role, '') AS role, coalesce(p.is_library, false) AS is_lib, coalesce(p.is_test, false) AS is_test";

    private const string QueryProjectContains =
        "MATCH (parent:Project)-[:CONTAINS]->(child:Project) RETURN parent.id AS src, child.id AS dst";

    private const string QueryGitRepoCount =
        "MATCH (g:GitSettings) RETURN count(g) AS cnt";
    private const string ColCnt = "cnt";

    private const string QueryDirectProjectDeps =
        "MATCH (a:Project)-[r:DEPENDS_ON]->(b:Project) RETURN a.id AS src, b.id AS dst, coalesce(r.source_dep, '') AS dep, coalesce(r.reason, 'package_dep') AS reason";

    private const string QueryInternalPackageDeps =
        "MATCH (consumer:Project)-[:DEPENDS_ON]->(pkg:Package)<-[:PRODUCES]-(producer:Project) WHERE consumer.id <> producer.id RETURN consumer.id AS src, producer.id AS dst, coalesce(pkg.name, '') AS pkg";

    private const string QueryDirectServiceCalls =
        "MATCH (a)-[r:SERVICE_CALL]->(b) WHERE (a:Project OR a:Workload) AND (b:Project OR b:Workload) RETURN a.id AS src, b.id AS dst, coalesce(r.matched_endpoint, r.url, '') AS route, coalesce(a.path, '') AS path, coalesce(b.path, '') AS dep";

    private const string QueryTopicPublishers =
        "MATCH (w)-[:PUBLISHES_TO]->(t:Topic) WHERE w:Project OR w:Workload OR w:Module RETURN coalesce(w.path, w.name, '') AS path, coalesce(t.name, '') AS topic";

    private const string QueryTopicSubscribers =
        "MATCH (w)-[:SUBSCRIBES_TO|TRIGGERS]-(t:Topic) WHERE (w:Project OR w:Workload OR w:Module) RETURN coalesce(w.path, w.name, '') AS path, coalesce(t.name, '') AS topic";

    internal const string QueryTableAccess =
        "MATCH (n)-[r:READS_FROM|WRITES_TO|USES_DB]->(t:Table) RETURN coalesce(n.file_path, n.path, '') AS path, coalesce(t.name, '') AS tbl, coalesce(t.schema, '') AS sch, coalesce(t.id, '') AS tid, type(r) AS rel";

    private const string ColSchema = "sch";
    private const string ColTableId = "tid";
    private const string ColRel = "rel";
    private const string RelWritesTo = "WRITES_TO";
    private const string ReasonPackageDep = "package_dep";

    private static readonly HashSet<string> NonCallableUnitLanguages = new(StringComparer.OrdinalIgnoreCase)
    {
        "terraform", "hcl", "shell", "bash", "sh", "powershell", "pwsh", "batch", "script", "sql"
    };

    private static readonly HashSet<string> MonorepoBucketFolders = new(StringComparer.OrdinalIgnoreCase)
    {
        "src", "services", "apps", "packages", "libs", "libraries", "modules",
        "projects", "backend", "frontend", "clients", "workers", "tools",
        "tests", "test", "core", "shared", "common", "internal", "cmd", "pkg"
    };

    private static readonly HashSet<string> IgnoredInfraTables = new(StringComparer.OrdinalIgnoreCase)
    {
        "flyway_schema_history", "databasechangelog", "databasechangeloglock",
        "__efmigrationshistory", "schema_migrations", "alembic_version", "typeorm_migrations"
    };

    private static readonly HashSet<string> GenericUnqualifiedTableNames = new(StringComparer.OrdinalIgnoreCase)
    {
        "users", "user", "groups", "group", "roles", "role", "permissions",
        "events", "logs", "tasks", "jobs", "items", "config", "configs",
        "settings", "locations", "location", "metadata", "audit", "audits",
        "sessions", "tokens", "notifications", "messages", "files", "documents",
        "tags", "categories", "status", "tenants", "accounts", "organizations"
    };

    private static readonly HashSet<string> IgnoredGenericTopics = new(StringComparer.OrdinalIgnoreCase)
    {
        "default", "dlq", "dead-letter", "health", "metrics", "telemetry", "logs", "audit"
    };

    internal sealed record RawProj(
        string Id,
        string Name,
        string NormPath,
        string Language,
        string Role,
        bool IsLibrary,
        bool IsTest);

    public static async Task<CoarsenedWorkspaceGraph> BuildAsync(
        IGraphClient db,
        CancellationToken ct = default)
    {
        var sw = Stopwatch.StartNew();
        var rawProjectsTask = LoadRawProjectsAsync(db, ct);
        var containsTask = db.ExecuteCypherAsync(QueryProjectContains, cancellationToken: ct);
        var gitTask = db.ExecuteCypherAsync(QueryGitRepoCount, cancellationToken: ct);
        var pkgTask = db.ExecuteCypherAsync(QueryInternalPackageDeps, cancellationToken: ct);
        var depTask = db.ExecuteCypherAsync(QueryDirectProjectDeps, cancellationToken: ct);
        var svcTask = db.ExecuteCypherAsync(QueryDirectServiceCalls, cancellationToken: ct);
        var pubsTask = db.ExecuteCypherAsync(QueryTopicPublishers, cancellationToken: ct);
        var subsTask = db.ExecuteCypherAsync(QueryTopicSubscribers, cancellationToken: ct);
        var tblTask = db.ExecuteCypherAsync(QueryTableAccess, cancellationToken: ct);

        await Task.WhenAll(rawProjectsTask, containsTask, gitTask, pkgTask, depTask, svcTask, pubsTask, subsTask, tblTask);

        var rawProjects = await rawProjectsTask;
        if (rawProjects.Count == 0)
        {
            return new CoarsenedWorkspaceGraph
            {
                RawProjectCount = 0,
                Units = [],
                Edges = [],
                ElapsedMs = sw.Elapsed.TotalMilliseconds
            };
        }

        var projById = rawProjects.ToDictionary(p => p.Id, p => p, StringComparer.OrdinalIgnoreCase);
        var parentByChild = ParseParentProjectMap(await containsTask, projById);
        var gitRes = await gitTask;
        var gitRepoCount = gitRes.Rows.Count > 0 ? gitRes.Rows[0][ColCnt].AsInt64() : 0L;
        var (units, unitsByKey, projToUnitKey, groupByTopRepoFolder) = GroupProjectsIntoUnits(rawProjects, parentByChild, projById, gitRepoCount);

        var unitByNormPath = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        var unitByProjName = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        for (var i = 0; i < rawProjects.Count; i++)
        {
            var p = rawProjects[i];
            if (!projToUnitKey.TryGetValue(p.Id, out var uKey)) continue;
            if (!string.IsNullOrEmpty(p.NormPath))
            {
                unitByNormPath.TryAdd(p.NormPath, uKey);
            }
            if (!string.IsNullOrEmpty(p.Name))
            {
                unitByProjName.TryAdd(p.Name, uKey);
            }
        }

        string? ResolveUnitByPathOrName(string? pathOrName) =>
            ResolveUnitCore(pathOrName, unitByNormPath, unitByProjName, unitsByKey, groupByTopRepoFolder);

        var edgeWeights = new Dictionary<(string From, string To), double>();
        var edgeReasons = new Dictionary<(string From, string To), HashSet<string>>();

        void AccumulateEdge(string? fromUnit, string? toUnit, double weight, string reason)
        {
            if (string.IsNullOrEmpty(fromUnit) || string.IsNullOrEmpty(toUnit) ||
                string.Equals(fromUnit, toUnit, StringComparison.OrdinalIgnoreCase) ||
                weight <= 0)
            {
                return;
            }
            if (unitsByKey.TryGetValue(fromUnit, out var fu) && fu.IsTestOnly) return;

            var key = (fromUnit, toUnit);
            edgeWeights[key] = edgeWeights.GetValueOrDefault(key) + weight;
            if (!edgeReasons.TryGetValue(key, out var rSet))
            {
                rSet = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                edgeReasons[key] = rSet;
            }
            if (rSet.Count < 6 && !string.IsNullOrWhiteSpace(reason))
            {
                rSet.Add(reason);
            }
        }

        AccumulateProjectAndServiceEdges(await pkgTask, await depTask, await svcTask, projById, projToUnitKey, unitsByKey, ResolveUnitByPathOrName, AccumulateEdge);
        AccumulateTopicSignals(await pubsTask, await subsTask, ResolveUnitByPathOrName, AccumulateEdge);
        AccumulateTableSignals(await tblTask, ResolveUnitByPathOrName, AccumulateEdge);

        var edges = edgeWeights
            .OrderByDescending(kv => kv.Value)
            .ThenBy(kv => kv.Key.From, StringComparer.Ordinal)
            .ThenBy(kv => kv.Key.To, StringComparer.Ordinal)
            .Select(kv => new SubgraphWeightedEdge
            {
                FromUnitId = kv.Key.From,
                ToUnitId = kv.Key.To,
                Weight = Math.Round(kv.Value, 4),
                Reasons = edgeReasons.TryGetValue(kv.Key, out var rs) ? rs.OrderBy(x => x, StringComparer.Ordinal).ToList() : []
            })
            .ToList();

        sw.Stop();
        return new CoarsenedWorkspaceGraph
        {
            RawProjectCount = rawProjects.Count,
            Units = units,
            Edges = edges,
            ElapsedMs = Math.Round(sw.Elapsed.TotalMilliseconds, 2)
        };
    }

    private static async Task<List<RawProj>> LoadRawProjectsAsync(IGraphClient db, CancellationToken ct)
    {
        var projRes = await db.ExecuteCypherAsync(QueryProjects, cancellationToken: ct);
        var rawProjects = new List<RawProj>(projRes.Rows.Count);
        foreach (var row in projRes.Rows)
        {
            var id = row[ColId].AsString();
            if (string.IsNullOrEmpty(id)) continue;
            var path = row[ColPath].AsString().Replace('\\', '/').Trim('/');
            rawProjects.Add(new RawProj(
                id,
                row[ColName].AsString(),
                path,
                row[ColLang].AsString(),
                row[ColRole].AsString(),
                row[ColIsLib].AsBool(),
                row[ColIsTest].AsBool()));
        }
        return rawProjects;
    }

    private static Dictionary<string, string> ParseParentProjectMap(
        CypherQueryResult containsRes,
        Dictionary<string, RawProj> projById)
    {
        var parentByChild = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        foreach (var row in containsRes.Rows)
        {
            var parentId = row[ColFrom].AsString();
            var childId = row[ColTo].AsString();
            if (projById.TryGetValue(parentId, out var parentProj) &&
                !string.IsNullOrEmpty(parentProj.NormPath) &&
                projById.ContainsKey(childId))
            {
                parentByChild[childId] = parentId;
            }
        }
        return parentByChild;
    }

    private static (List<SubgraphUnit> Units, Dictionary<string, SubgraphUnit> UnitsByKey, Dictionary<string, string> ProjToUnitKey, bool GroupByRepo)
        GroupProjectsIntoUnits(
            List<RawProj> rawProjects,
            Dictionary<string, string> parentByChild,
            Dictionary<string, RawProj> projById,
            long gitRepoCount)
    {
        var distinctTopRepoFolders = rawProjects
            .Select(p => ExtractFirstSegment(p.NormPath))
            .Where(s => !string.IsNullOrEmpty(s) && !MonorepoBucketFolders.Contains(s))
            .Distinct(StringComparer.OrdinalIgnoreCase)
            .Count();
        var groupByTopRepoFolder = gitRepoCount switch
        {
            1 => false,
            >= 2 => true,
            _ => distinctTopRepoFolders >= 2
        };

        var projToUnitKey = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        var unitMembers = new Dictionary<string, List<RawProj>>(StringComparer.OrdinalIgnoreCase);
        var sliceStemCounts = !groupByTopRepoFolder && rawProjects.Count >= MinProjectsForSliceCoarsening
            ? CountMultiProjectSliceStems(rawProjects, parentByChild, projById)
            : null;

        foreach (var p in rawProjects)
        {
            var rootProj = ResolveTopmostProjectAncestor(p, parentByChild, projById);
            var topSeg = ExtractFirstSegment(rootProj.NormPath);
            string unitKey;
            if (groupByTopRepoFolder && !string.IsNullOrEmpty(topSeg) && !MonorepoBucketFolders.Contains(topSeg))
            {
                unitKey = RepoUnitPrefix + topSeg.ToLowerInvariant();
            }
            else if (sliceStemCounts != null &&
                     !rootProj.IsTest &&
                     TryExtractMultiSegmentSliceStem(rootProj.Name, out var sliceStem, out var stemOriginal) &&
                     sliceStemCounts.GetValueOrDefault(sliceStem) >= 2)
            {
                unitKey = SliceUnitPrefix + stemOriginal;
            }
            else
            {
                unitKey = ProjUnitPrefix + rootProj.Id;
            }

            projToUnitKey[p.Id] = unitKey;
            if (!unitMembers.TryGetValue(unitKey, out var list))
            {
                list = [];
                unitMembers[unitKey] = list;
            }
            list.Add(p);
        }

        var units = new List<SubgraphUnit>(unitMembers.Count);
        var unitsByKey = new Dictionary<string, SubgraphUnit>(StringComparer.OrdinalIgnoreCase);
        foreach (var (uKey, members) in unitMembers.OrderBy(kv => kv.Key, StringComparer.OrdinalIgnoreCase))
        {
            var unit = BuildUnitFromMembers(uKey, members);
            units.Add(unit);
            unitsByKey[uKey] = unit;
        }

        return (units, unitsByKey, projToUnitKey, groupByTopRepoFolder);
    }

    private static string? ResolveUnitCore(
        string? pathOrName,
        Dictionary<string, string> unitByNormPath,
        Dictionary<string, string> unitByProjName,
        Dictionary<string, SubgraphUnit> unitsByKey,
        bool groupByTopRepoFolder)
    {
        if (string.IsNullOrWhiteSpace(pathOrName)) return null;
        var norm = pathOrName.Replace('\\', '/').Trim('/');
        if (unitByNormPath.TryGetValue(norm, out var exactUnit))
        {
            return exactUnit;
        }

        var slashIdx = norm.LastIndexOf('/');
        while (slashIdx > 0)
        {
            if (unitByNormPath.TryGetValue(norm[..slashIdx], out var ancestorUnit))
            {
                return ancestorUnit;
            }
            slashIdx = norm.LastIndexOf('/', slashIdx - 1);
        }

        if (groupByTopRepoFolder)
        {
            var repoKey = RepoUnitPrefix + ExtractFirstSegment(norm).ToLowerInvariant();
            if (unitsByKey.ContainsKey(repoKey)) return repoKey;
        }

        return unitByProjName.GetValueOrDefault(norm);
    }

    private static void AccumulateProjectAndServiceEdges(
        CypherQueryResult pkgRes,
        CypherQueryResult depRes,
        CypherQueryResult svcRes,
        Dictionary<string, RawProj> projById,
        Dictionary<string, string> projToUnitKey,
        Dictionary<string, SubgraphUnit> unitsByKey,
        Func<string?, string?> resolveUnitByPath,
        Action<string?, string?, double, string> accumulate)
    {
        // 1. Canonical internal package dependencies first (deduplicated per (consumerUnit, producerUnit, pkgName))
        var pkgConsumers = new Dictionary<string, HashSet<string>>(StringComparer.OrdinalIgnoreCase);
        var uniquePkgTriples = new HashSet<(string Cu, string Pu, string Pkg)>();
        var seenInternalPkgByPairAndName = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var seenInternalPkgPairs = new HashSet<(string Cu, string Pu)>();

        foreach (var row in pkgRes.Rows)
        {
            var srcId = row[ColFrom].AsString();
            if (projById.TryGetValue(srcId, out var sp) && sp.IsTest) continue;
            var cu = projToUnitKey.GetValueOrDefault(srcId);
            var pu = projToUnitKey.GetValueOrDefault(row[ColTo].AsString());
            var pkgName = row[ColPkg].AsString().Trim();
            if (string.IsNullOrEmpty(cu) || string.IsNullOrEmpty(pu) || string.IsNullOrEmpty(pkgName) ||
                string.Equals(cu, pu, StringComparison.OrdinalIgnoreCase))
            {
                continue;
            }
            if (!pkgConsumers.TryGetValue(pkgName, out var cSet))
            {
                cSet = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                pkgConsumers[pkgName] = cSet;
            }
            cSet.Add(cu);
            if (uniquePkgTriples.Add((cu.ToLowerInvariant(), pu.ToLowerInvariant(), pkgName.ToLowerInvariant())))
            {
                seenInternalPkgByPairAndName.Add($"{cu}|{pu}|{pkgName}");
                seenInternalPkgPairs.Add((cu.ToLowerInvariant(), pu.ToLowerInvariant()));
            }
        }

        foreach (var row in pkgRes.Rows)
        {
            var srcId = row[ColFrom].AsString();
            if (projById.TryGetValue(srcId, out var sp) && sp.IsTest) continue;
            var cu = projToUnitKey.GetValueOrDefault(srcId);
            var pu = projToUnitKey.GetValueOrDefault(row[ColTo].AsString());
            var pkgName = row[ColPkg].AsString().Trim();
            if (string.IsNullOrEmpty(cu) || string.IsNullOrEmpty(pu) || string.IsNullOrEmpty(pkgName) ||
                string.Equals(cu, pu, StringComparison.OrdinalIgnoreCase))
            {
                continue;
            }
            var dedupKey = (cu.ToLowerInvariant(), pu.ToLowerInvariant(), pkgName.ToLowerInvariant());
            if (!uniquePkgTriples.Remove(dedupKey)) continue;

            var deg = pkgConsumers.TryGetValue(pkgName, out var s) ? s.Count : 1;
            accumulate(cu, pu, 3.0 / Math.Log2(2.0 + deg), $"internal_pkg:{pkgName}");
        }

        // 2. Direct Project -> Project DEPENDS_ON (skipping duplicate package_dep edges already represented by internal_pkg)
        var seenDirectDeps = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var row in depRes.Rows)
        {
            var srcId = row[ColFrom].AsString();
            var dstId = row[ColTo].AsString();
            if (!projById.TryGetValue(srcId, out var srcProj) || !projById.TryGetValue(dstId, out var dstProj)) continue;
            if (srcProj.IsTest) continue;

            var uFrom = projToUnitKey.GetValueOrDefault(srcId);
            var uTo = projToUnitKey.GetValueOrDefault(dstId);
            if (string.IsNullOrEmpty(uFrom) || string.IsNullOrEmpty(uTo) || string.Equals(uFrom, uTo, StringComparison.OrdinalIgnoreCase))
            {
                continue;
            }

            var depLabel = row[ColDep].AsString().Trim();
            var rsn = row[ColReason].AsString().Trim();
            if (rsn.Equals(ReasonPackageDep, StringComparison.OrdinalIgnoreCase))
            {
                if ((!string.IsNullOrEmpty(depLabel) && seenInternalPkgByPairAndName.Contains($"{uFrom}|{uTo}|{depLabel}")) ||
                    seenInternalPkgPairs.Contains((uFrom.ToLowerInvariant(), uTo.ToLowerInvariant())))
                {
                    continue;
                }
            }

            var reasonText = !string.IsNullOrEmpty(depLabel) ? $"{rsn}:{depLabel}" : $"{rsn}:{dstProj.Name}";
            if (!seenDirectDeps.Add($"{uFrom}|{uTo}|{reasonText}")) continue;
            accumulate(uFrom, uTo, 3.0, reasonText);
        }

        // 3. Verified runtime SERVICE_CALL edges (never targeting terraform/shell/library/test units)
        var seenSvcCalls = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var row in svcRes.Rows)
        {
            var srcId = row[ColFrom].AsString();
            var dstId = row[ColTo].AsString();
            if (projById.TryGetValue(srcId, out var srcP) && srcP.IsTest) continue;
            if (projById.TryGetValue(dstId, out var dstP) &&
                (dstP.IsLibrary || dstP.IsTest || NonCallableUnitLanguages.Contains(dstP.Language)))
            {
                continue;
            }

            var uFrom = projToUnitKey.GetValueOrDefault(srcId) ?? resolveUnitByPath(row[ColPath].AsString());
            var uTo = projToUnitKey.GetValueOrDefault(dstId) ?? resolveUnitByPath(row[ColDep].AsString());
            if (string.IsNullOrEmpty(uFrom) || string.IsNullOrEmpty(uTo) || string.Equals(uFrom, uTo, StringComparison.OrdinalIgnoreCase))
            {
                continue;
            }
            if (unitsByKey.TryGetValue(uTo, out var targetUnit) &&
                (targetUnit.IsLibraryOnly || targetUnit.IsTestOnly || NonCallableUnitLanguages.Contains(targetUnit.PrimaryLanguage)))
            {
                continue;
            }

            var route = row[ColRoute].AsString().Trim();
            var label = !string.IsNullOrEmpty(route) ? $"service_call:{route}" : DefaultServiceCallLabel;
            if (!seenSvcCalls.Add($"{uFrom}|{uTo}|{label}")) continue;
            accumulate(uFrom, uTo, 2.5, label);
        }
    }

    private static void AccumulateTopicSignals(
        CypherQueryResult pubs,
        CypherQueryResult subs,
        Func<string?, string?> resolveUnitByPath,
        Action<string?, string?, double, string> accumulate)
    {
        var pubUnitsByTopic = GroupUnitsByResource(pubs, ColTopic, IgnoredGenericTopics, resolveUnitByPath);
        var subUnitsByTopic = GroupUnitsByResource(subs, ColTopic, IgnoredGenericTopics, resolveUnitByPath);

        foreach (var (topic, pubSet) in pubUnitsByTopic)
        {
            if (!subUnitsByTopic.TryGetValue(topic, out var subSet)) continue;
            var totalParticipants = pubSet.Union(subSet, StringComparer.OrdinalIgnoreCase).Count();
            if (totalParticipants < 2) continue;
            var w = 2.5 / Math.Log2(2.0 + totalParticipants);
            foreach (var pu in pubSet)
            {
                foreach (var su in subSet)
                {
                    if (!string.Equals(pu, su, StringComparison.OrdinalIgnoreCase))
                    {
                        accumulate(su, pu, w, $"shared_topic:{topic}");
                    }
                }
            }
        }
    }

    private static void AccumulateTableSignals(
        CypherQueryResult tblRes,
        Func<string?, string?> resolveUnitByPath,
        Action<string?, string?, double, string> accumulate)
    {
        var unitsByQualifiedTable = new Dictionary<string, (string DisplayLabel, HashSet<string> Writers, HashSet<string> Readers)>(StringComparer.OrdinalIgnoreCase);

        foreach (var row in tblRes.Rows)
        {
            var rawTbl = row[ColTable].AsString();
            if (string.IsNullOrWhiteSpace(rawTbl) || rawTbl.IndexOfAny(['\n', '\r', '\t']) >= 0) continue;

            var rawSchema = row[ColSchema].AsString().Trim();
            var rawTid = row[ColTableId].AsString().Trim();
            if (!TryNormalizeSharedTableKey(rawTbl, rawSchema, rawTid, out var groupKey, out var displayLabel))
            {
                continue;
            }

            var u = resolveUnitByPath(row[ColPath].AsString());
            if (string.IsNullOrEmpty(u)) continue;

            if (!unitsByQualifiedTable.TryGetValue(groupKey, out var entry))
            {
                entry = (displayLabel, new HashSet<string>(StringComparer.OrdinalIgnoreCase), new HashSet<string>(StringComparer.OrdinalIgnoreCase));
                unitsByQualifiedTable[groupKey] = entry;
            }

            var rel = row[ColRel].AsString();
            if (string.Equals(rel, RelWritesTo, StringComparison.OrdinalIgnoreCase))
            {
                entry.Writers.Add(u);
            }
            else
            {
                entry.Readers.Add(u);
            }
        }

        foreach (var (_, (displayLabel, writers, readers)) in unitsByQualifiedTable)
        {
            // Shared-table coupling requires at least one writer in the workspace (dataflow),
            // which naturally excludes read-only system catalogs without hardcoded schema denylists.
            if (writers.Count == 0) continue;

            var allUnits = new HashSet<string>(writers, StringComparer.OrdinalIgnoreCase);
            allUnits.UnionWith(readers);
            if (allUnits.Count is < 2 or > 5) continue;

            var w = 1.0 / Math.Log2(2.0 + allUnits.Count);
            var seenPairs = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (var writer in writers)
            {
                foreach (var other in allUnits)
                {
                    if (string.Equals(writer, other, StringComparison.OrdinalIgnoreCase)) continue;
                    var pairKey = string.Compare(writer, other, StringComparison.OrdinalIgnoreCase) < 0
                        ? $"{writer}|{other}"
                        : $"{other}|{writer}";
                    if (!seenPairs.Add(pairKey)) continue;
                    accumulate(writer, other, w, $"shared_table:{displayLabel}");
                }
            }
        }
    }

    private static bool TryNormalizeSharedTableKey(
        string rawTbl,
        string rawSchema,
        string rawTid,
        out string groupKey,
        out string displayLabel)
    {
        groupKey = string.Empty;
        displayLabel = string.Empty;

        var trimmedTbl = rawTbl.Trim();
        if (!ResourceNamingHelper.IsValidTableIdentifier(trimmedTbl)) return false;

        string? explicitSchema = !string.IsNullOrWhiteSpace(rawSchema) ? rawSchema.Trim() : null;
        var cleanTbl = trimmedTbl;
        var dotIdx = cleanTbl.LastIndexOf('.');
        if (dotIdx > 0 && dotIdx < cleanTbl.Length - 1)
        {
            explicitSchema ??= cleanTbl[..dotIdx].Trim();
            cleanTbl = cleanTbl[(dotIdx + 1)..].Trim();
        }

        if (cleanTbl.Length <= 2 ||
            IgnoredInfraTables.Contains(cleanTbl) ||
            ResourceNamingHelper.SystemCatalogTables.Contains(cleanTbl) ||
            ResourceNamingHelper.IsSystemCatalogSchema(explicitSchema))
        {
            return false;
        }

        var concreteDb = TryExtractConcreteDbFromTableId(rawTid, ref explicitSchema);
        if (ResourceNamingHelper.IsSystemCatalogSchema(explicitSchema))
        {
            return false;
        }

        var nonDefaultSchema = !string.IsNullOrEmpty(explicitSchema) &&
                               !explicitSchema.Equals("public", StringComparison.OrdinalIgnoreCase) &&
                               !explicitSchema.Equals("dbo", StringComparison.OrdinalIgnoreCase) &&
                               !explicitSchema.Equals("main", StringComparison.OrdinalIgnoreCase) &&
                               !explicitSchema.Equals("default", StringComparison.OrdinalIgnoreCase)
            ? explicitSchema.ToLowerInvariant()
            : null;

        var qualifier = !string.IsNullOrEmpty(concreteDb) && !string.IsNullOrEmpty(nonDefaultSchema)
            ? $"{concreteDb}:{nonDefaultSchema}"
            : (!string.IsNullOrEmpty(concreteDb) ? concreteDb : nonDefaultSchema);

        // Never link projects on an unqualified generic table name when database/schema is unknown or default
        if (string.IsNullOrEmpty(qualifier) && GenericUnqualifiedTableNames.Contains(cleanTbl))
        {
            return false;
        }

        groupKey = string.IsNullOrEmpty(qualifier)
            ? cleanTbl.ToLowerInvariant()
            : $"{qualifier}.{cleanTbl.ToLowerInvariant()}";
        displayLabel = !string.IsNullOrEmpty(nonDefaultSchema)
            ? $"{nonDefaultSchema}.{cleanTbl}"
            : cleanTbl;
        return true;
    }

    private static string? TryExtractConcreteDbFromTableId(string rawTid, ref string? explicitSchema)
    {
        const string resDbMarker = ":res:db:";
        const string datasetMarker = ":dataset:";
        if (string.IsNullOrEmpty(rawTid)) return null;

        var dsIdx = rawTid.IndexOf(datasetMarker, StringComparison.OrdinalIgnoreCase);
        if (dsIdx >= 0)
        {
            var afterDs = rawTid[(dsIdx + datasetMarker.Length)..];
            var nextColon = afterDs.IndexOf(':');
            if (nextColon > 0 && string.IsNullOrEmpty(explicitSchema))
            {
                explicitSchema = afterDs[..nextColon];
            }
        }

        var dbIdx = rawTid.IndexOf(resDbMarker, StringComparison.OrdinalIgnoreCase);
        if (dbIdx < 0) return null;

        var afterDb = rawTid[(dbIdx + resDbMarker.Length)..];
        var parts = afterDb.Split(':');
        if (parts.Length < 2) return null;

        var dbCandidate = parts[1].Trim().ToLowerInvariant();
        if (string.IsNullOrEmpty(dbCandidate) ||
            ResourceNamingHelper.AbstractEngineNames.Contains(dbCandidate) ||
            ResourceNamingHelper.IsGenericConfigKey(dbCandidate))
        {
            return null;
        }
        return dbCandidate;
    }

    private static Dictionary<string, HashSet<string>> GroupUnitsByResource(
        CypherQueryResult res,
        string resourceCol,
        HashSet<string> ignored,
        Func<string?, string?> resolveUnitByPath)
    {
        var map = new Dictionary<string, HashSet<string>>(StringComparer.OrdinalIgnoreCase);
        foreach (var row in res.Rows)
        {
            var name = row[resourceCol].AsString().Trim();
            if (string.IsNullOrEmpty(name) || ignored.Contains(name)) continue;
            var u = resolveUnitByPath(row[ColPath].AsString());
            if (string.IsNullOrEmpty(u)) continue;
            if (!map.TryGetValue(name, out var set))
            {
                set = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                map[name] = set;
            }
            set.Add(u);
        }
        return map;
    }

    private static RawProj ResolveTopmostProjectAncestor(
        RawProj start,
        Dictionary<string, string> parentByChild,
        Dictionary<string, RawProj> projById)
    {
        var curr = start;
        var visited = new HashSet<string>(StringComparer.OrdinalIgnoreCase) { curr.Id };
        while (parentByChild.TryGetValue(curr.Id, out var parentId) &&
               visited.Add(parentId) &&
               projById.TryGetValue(parentId, out var parentProj) &&
               !string.IsNullOrEmpty(parentProj.NormPath))
        {
            curr = parentProj;
        }
        return curr;
    }

    private static SubgraphUnit BuildUnitFromMembers(string unitKey, List<RawProj> members)
    {
        var nonTest = members.Where(m => !m.IsTest).ToList();
        var effective = nonTest.Count > 0 ? nonTest : members;

        var primaryLang = effective
            .Where(m => !string.IsNullOrWhiteSpace(m.Language))
            .GroupBy(m => m.Language.ToLowerInvariant())
            .OrderByDescending(g => g.Count())
            .Select(g => g.Key)
            .FirstOrDefault() ?? UnknownLanguage;

        var langs = effective
            .Select(m => m.Language.ToLowerInvariant())
            .Where(l => !string.IsNullOrWhiteSpace(l))
            .Distinct(StringComparer.OrdinalIgnoreCase)
            .OrderBy(l => l, StringComparer.OrdinalIgnoreCase)
            .ToList();

        string name;
        string rootPath;
        if (unitKey.StartsWith(RepoUnitPrefix, StringComparison.Ordinal))
        {
            var repoFolder = ExtractFirstSegment(members[0].NormPath);
            name = repoFolder;
            rootPath = repoFolder;
        }
        else if (unitKey.StartsWith(SliceUnitPrefix, StringComparison.Ordinal))
        {
            name = unitKey[SliceUnitPrefix.Length..];
            var shortest = members.OrderBy(m => m.NormPath.Length).First();
            rootPath = ExtractParentDirectory(shortest.NormPath);
        }
        else
        {
            var shortest = members.OrderBy(m => m.NormPath.Length).First();
            name = shortest.Name;
            rootPath = shortest.NormPath;
        }

        return new SubgraphUnit
        {
            Id = unitKey,
            Name = name,
            RootPath = rootPath,
            PrimaryLanguage = primaryLang,
            Languages = langs,
            MemberProjectCount = members.Count,
            MemberProjects = members.Select(m => m.Name).Distinct(StringComparer.OrdinalIgnoreCase).OrderBy(x => x, StringComparer.OrdinalIgnoreCase).ToList(),
            IsLibraryOnly = nonTest.Count > 0 && nonTest.All(m => m.IsLibrary || string.Equals(m.Role, RoleLibrary, StringComparison.OrdinalIgnoreCase)),
            IsTestOnly = nonTest.Count == 0
        };
    }

    private static Dictionary<string, int> CountMultiProjectSliceStems(
        List<RawProj> rawProjects,
        Dictionary<string, string> parentByChild,
        Dictionary<string, RawProj> projById)
    {
        var seenRoots = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var counts = new Dictionary<string, int>(StringComparer.OrdinalIgnoreCase);
        foreach (var p in rawProjects)
        {
            var root = ResolveTopmostProjectAncestor(p, parentByChild, projById);
            if (root.IsTest || !seenRoots.Add(root.Id)) continue;
            if (TryExtractMultiSegmentSliceStem(root.Name, out var stemLower, out _))
            {
                counts[stemLower] = counts.GetValueOrDefault(stemLower) + 1;
            }
        }
        return counts;
    }

    private static bool TryExtractMultiSegmentSliceStem(string projectName, out string stemLower, out string stemOriginal)
    {
        stemLower = string.Empty;
        stemOriginal = string.Empty;
        if (string.IsNullOrWhiteSpace(projectName)) return false;

        var sep = projectName.Contains('.') ? '.' : (projectName.Contains('-') ? '-' : '\0');
        if (sep == '\0') return false;

        var parts = projectName.Split(sep, StringSplitOptions.RemoveEmptyEntries);
        if (parts.Length < 3) return false;

        var suffix = parts[^1];
        if (!LayerSliceSuffixes.Contains(suffix)) return false;

        for (var i = 0; i < parts.Length - 1; i++)
        {
            if (SharedStemStopWords.Contains(parts[i])) return false;
        }

        stemOriginal = string.Join(sep, parts[..^1]);
        stemLower = stemOriginal.ToLowerInvariant();
        return true;
    }

    private static string ExtractParentDirectory(string normPath)
    {
        if (string.IsNullOrEmpty(normPath)) return string.Empty;
        var lastSlash = normPath.LastIndexOf('/');
        return lastSlash > 0 ? normPath[..lastSlash] : normPath;
    }

    internal static string ExtractFirstSegment(string normPath)
    {
        if (string.IsNullOrEmpty(normPath)) return string.Empty;
        var slash = normPath.IndexOf('/');
        return slash > 0 ? normPath[..slash] : normPath;
    }
}
