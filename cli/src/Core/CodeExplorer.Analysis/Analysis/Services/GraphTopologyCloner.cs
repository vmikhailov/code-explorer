using CodeExplorer.Core.Protocol;

namespace CodeExplorer.Core.Analysis;

internal static class GraphTopologyCloner
{
    private const string ColKind = "kind";
    private const string ColName = "name";
    private const string ColPath = "path";
    private const string ColId = "id";
    private const string LegacyWorkspaceProjectPrefix = "workspace:project:";

    public static GraphDataDto Clone(GraphDataDto source)
    {
        var nodes = new List<GraphNodeDto>(source.Nodes.Count);
        for (var i = 0; i < source.Nodes.Count; i++)
        {
            var n = source.Nodes[i];
            nodes.Add(new GraphNodeDto
            {
                Id = n.Id,
                Kind = n.Kind,
                Name = n.Name,
                DisplayName = n.DisplayName,
                FilePath = n.FilePath,
                LineStart = n.LineStart,
                LineEnd = n.LineEnd,
                ParentId = n.ParentId,
                IsSystemNode = n.IsSystemNode,
                Properties = n.Properties != null
                    ? new Dictionary<string, string>(n.Properties, StringComparer.Ordinal)
                    : null
            });
        }

        var edges = new List<GraphEdgeDto>(source.Edges.Count);
        for (var i = 0; i < source.Edges.Count; i++)
        {
            var e = source.Edges[i];
            edges.Add(new GraphEdgeDto
            {
                Id = e.Id,
                Source = e.Source,
                Target = e.Target,
                Kind = e.Kind,
                Category = e.Category,
                IsTransitive = e.IsTransitive,
                IsInferred = e.IsInferred,
                Properties = e.Properties != null
                    ? new Dictionary<string, string>(e.Properties, StringComparer.Ordinal)
                    : null
            });
        }

        return new GraphDataDto
        {
            Nodes = nodes,
            Edges = edges,
            Metadata = source.Metadata != null
                ? new Dictionary<string, string>(source.Metadata, StringComparer.Ordinal)
                : new Dictionary<string, string>(StringComparer.Ordinal)
        };
    }

    public static (List<string> AllProjects, Dictionary<string, string> ProjectPaths) ExtractProjectCatalog(CypherQueryResult nodesRes)
    {
        var seenNames = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var allProjects = new List<string>();
        var projectPaths = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        var wsProjPrefix = $"{OntologyConstants.IdPrefixes.Workspace}:{OntologyConstants.IdPrefixes.Project}:";
        var fullWsProjPrefix = $"workspace:{OntologyConstants.IdPrefixes.Project}:";

        foreach (var row in nodesRes.Rows)
        {
            var kind = row.GetStringProp(ColKind);
            if (kind is not ("Project" or "Service" or "App" or "Worker" or "Library" or "CliTool" or "FrontendApp" or "SharedLibrary"))
            {
                continue;
            }

            var name = row.GetStringProp(ColName);
            if (string.IsNullOrEmpty(name)) continue;

            if (seenNames.Add(name))
            {
                allProjects.Add(name);
            }

            if (!projectPaths.ContainsKey(name))
            {
                var path = row.GetStringProp(ColPath);
                if (string.IsNullOrEmpty(path))
                {
                    var id = row.GetStringProp(ColId);
                    path = TryExtractPathFromProjectId(id, wsProjPrefix, fullWsProjPrefix);
                }

                if (!string.IsNullOrEmpty(path))
                {
                    projectPaths[name] = path;
                }
            }
        }

        allProjects.Sort(StringComparer.Ordinal);
        return (allProjects, projectPaths);
    }

    private static string TryExtractPathFromProjectId(string id, string wsProjPrefix, string fullWsProjPrefix)
    {
        if (string.IsNullOrEmpty(id)) return string.Empty;
        if (id.StartWithIC(wsProjPrefix)) return id[wsProjPrefix.Length..];
        if (id.StartWithIC(fullWsProjPrefix)) return id[fullWsProjPrefix.Length..];
        if (id.StartWithIC(LegacyWorkspaceProjectPrefix)) return id[LegacyWorkspaceProjectPrefix.Length..];
        return string.Empty;
    }
}
