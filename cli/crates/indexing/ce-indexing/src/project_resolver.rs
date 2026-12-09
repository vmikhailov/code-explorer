//! Pure Layer 2 manifest UAST extractor & cross-manifest inheritance resolver (zero `std::fs`).
//!
//! Lowers `WorkspaceDeclaration`, `ProjectDeclaration`, and `PropertySheetDeclaration` nodes
//! from `ce_uast::UastArena` into cached [`ManifestSnapshot`]s, then resolves ancestor property
//! sheets (`Directory.Build.props`, `Directory.Packages.props`, Cargo `[workspace.dependencies]`,
//! parent `pom.xml`, `pnpm-workspace.yaml`, `tsconfig.json` `extends`) and local `ProjectReference`
//! links strictly in memory.

use ce_ontology::{
    DependencyEdgeProps, EdgeData, GraphNode, NodeData, NodeKind, PackageProps, ProjectProps,
    RelationshipKind,
};
use ce_parser_sdk::ParserId;
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRefKind, ProjectRoleHint, UastArena,
};
use rustc_hash::FxHashMap;

use crate::graph::{NodeIdx, WorkGraph};
use crate::ids::{self, normalize_rel_path};
use crate::ownership::{OwnershipIndex, ResolvedProject};
use crate::snapshot::{
    ManifestDependency, ManifestKind, ManifestProjectRef, ManifestSnapshot, ParsedManifestData,
};

/// Input metadata for [`extract_manifest_snapshot`].
pub struct ManifestExtractInput<'a> {
    pub source: &'a str,
    pub parser_id: ParserId,
    pub rel_path: &'a str,
    pub rel_dir: &'a str,
    pub content_hash: String,
    pub default_ecosystem: &'a str,
    pub is_aggregator_file: bool,
}

/// Extracts a [`ManifestSnapshot`] from a single manifest file's canonical [`UastArena`].
pub fn extract_manifest_snapshot(
    arena: &UastArena,
    root: NodeId,
    input: ManifestExtractInput<'_>,
) -> ManifestSnapshot {
    let mut declarations = Vec::new();
    collect_manifest_decls(
        arena,
        root,
        input.source,
        input.rel_path,
        input.default_ecosystem,
        input.is_aggregator_file,
        &mut declarations,
    );

    ManifestSnapshot {
        parser_id: input.parser_id.as_str().to_owned(),
        rel_path: input.rel_path.to_owned(),
        rel_dir: input.rel_dir.to_owned(),
        content_hash: input.content_hash,
        declarations,
    }
}

fn collect_manifest_decls(
    arena: &UastArena,
    node_id: NodeId,
    source: &str,
    rel_path: &str,
    default_ecosystem: &str,
    is_aggregator_file: bool,
    out: &mut Vec<ParsedManifestData>,
) {
    let Some(node) = arena.get(node_id) else {
        return;
    };
    match &node.payload {
        NodePayload::WorkspaceDeclaration {
            name,
            ecosystem,
            members,
            dependencies,
            properties,
        } => {
            let name_s = non_empty_or_stem(arena.slice_trimmed(*name, source), rel_path);
            let eco = non_empty_or(arena.slice_trimmed(*ecosystem, source), default_ecosystem);
            out.push(ParsedManifestData {
                kind: ManifestKind::Workspace,
                name: name_s,
                package_name: None,
                ecosystem: eco,
                project_type: "workspace".to_owned(),
                role: NodeKind::Project,
                is_test: false,
                is_aggregator: true,
                extends: None,
                dependencies: read_dependencies(arena, *dependencies, source),
                project_refs: read_project_refs(arena, *members, source, true),
                properties: read_properties(arena, *properties, source),
                excluded_paths: Vec::new(),
            });
        }
        NodePayload::ProjectDeclaration {
            name,
            package_name,
            ecosystem,
            project_type,
            role_hint,
            is_test,
            dependencies,
            project_refs,
            properties,
            entries,
        } => {
            let name_s = non_empty_or_stem(arena.slice_trimmed(*name, source), rel_path);
            let pkg = non_empty_opt(arena.slice_trimmed(*package_name, source));
            let eco = non_empty_or(arena.slice_trimmed(*ecosystem, source), default_ecosystem);
            let ptype = non_empty_or(arena.slice_trimmed(*project_type, source), &eco);
            let role = map_role_hint(*role_hint, *is_test);
            let excluded_paths = read_excluded_entries(arena, *entries, source);
            out.push(ParsedManifestData {
                kind: ManifestKind::Project,
                name: name_s,
                package_name: pkg,
                ecosystem: eco,
                project_type: ptype,
                role,
                is_test: *is_test,
                is_aggregator: is_aggregator_file,
                extends: None,
                dependencies: read_dependencies(arena, *dependencies, source),
                project_refs: read_project_refs(arena, *project_refs, source, false),
                properties: read_properties(arena, *properties, source),
                excluded_paths,
            });
        }
        NodePayload::PropertySheetDeclaration {
            ecosystem,
            extends,
            dependencies,
            properties,
            ..
        } => {
            let eco = non_empty_or(arena.slice_trimmed(*ecosystem, source), default_ecosystem);
            let props = read_properties(arena, *properties, source);
            let excluded_paths = props
                .iter()
                .filter(|(k, v)| {
                    k.eq_ignore_ascii_case("outDir")
                        && !v.trim().is_empty()
                        && v.trim() != "."
                        && v.trim() != "./"
                })
                .map(|(_, v)| v.trim().to_owned())
                .collect();
            out.push(ParsedManifestData {
                kind: ManifestKind::PropertySheet,
                name: file_stem(rel_path).to_owned(),
                package_name: None,
                ecosystem: eco,
                project_type: "property-sheet".to_owned(),
                role: NodeKind::Project,
                is_test: false,
                is_aggregator: true,
                extends: non_empty_opt(arena.slice_trimmed(*extends, source)),
                dependencies: read_dependencies(arena, *dependencies, source),
                project_refs: Vec::new(),
                properties: props,
                excluded_paths,
            });
        }
        _ => {
            let mut kids = Vec::new();
            arena.visit_direct_children(node_id, |c| kids.push(c));
            for c in kids {
                collect_manifest_decls(
                    arena,
                    c,
                    source,
                    rel_path,
                    default_ecosystem,
                    is_aggregator_file,
                    out,
                );
            }
        }
    }
}

fn read_dependencies(arena: &UastArena, range: NodeRange, source: &str) -> Vec<ManifestDependency> {
    let mut deps = Vec::new();
    for &cid in arena.children_of(range) {
        if let Some(n) = arena.get(cid)
            && let NodePayload::PackageDependency {
                name,
                version,
                scope,
                is_workspace_inherited,
            } = &n.payload
        {
            let dep_name = arena.slice_trimmed(*name, source);
            if dep_name.is_empty() {
                continue;
            }
            deps.push(ManifestDependency {
                name: dep_name.to_owned(),
                version: non_empty_opt(arena.slice_trimmed(*version, source)),
                scope: Some(scope_label(*scope).to_owned()),
                is_workspace_inherited: *is_workspace_inherited,
            });
        }
    }
    deps
}

fn read_project_refs(
    arena: &UastArena,
    range: NodeRange,
    source: &str,
    default_member: bool,
) -> Vec<ManifestProjectRef> {
    let mut refs = Vec::new();
    for &cid in arena.children_of(range) {
        if let Some(n) = arena.get(cid)
            && let NodePayload::ProjectReference {
                target_path,
                alias,
                kind,
            } = &n.payload
        {
            let target = arena.slice_trimmed(*target_path, source);
            if target.is_empty() {
                continue;
            }
            refs.push(ManifestProjectRef {
                target_path: target.to_owned(),
                alias: non_empty_opt(arena.slice_trimmed(*alias, source)),
                is_workspace_member: default_member
                    || matches!(kind, ProjectRefKind::SolutionMember | ProjectRefKind::WorkspaceGlob),
            });
        }
    }
    refs
}

fn read_excluded_entries(
    arena: &UastArena,
    range: ce_uast::NodeRange,
    source: &str,
) -> Vec<String> {
    let mut out = Vec::new();
    for &cid in arena.children_of(range) {
        if let Some(node) = arena.get(cid)
            && let NodePayload::FileEntry {
                path,
                kind: ce_uast::FileEntryKind::Excluded,
            } = &node.payload
        {
            let p = arena.slice_trimmed(*path, source);
            if !p.is_empty() && !p.contains('*') && p != "." && p != "./" {
                out.push(p.to_owned());
            }
        }
    }
    out
}

fn read_properties(arena: &UastArena, range: NodeRange, source: &str) -> Vec<(String, String)> {
    let mut props = Vec::new();
    for &cid in arena.children_of(range) {
        if let Some(n) = arena.get(cid)
            && let NodePayload::BuildProperty { key, value } = &n.payload
        {
            let k = arena.slice_trimmed(*key, source);
            let v = arena.slice_trimmed(*value, source);
            if !k.is_empty() {
                props.push((k.to_owned(), v.to_owned()));
            }
        }
    }
    props
}

/// Resolves cross-manifest inheritance, emits Layer 2 `Project` / `Package` nodes and
/// `DEPENDS_ON` / `CONTAINS` / `LOCATED_IN` edges into `graph`, and builds [`OwnershipIndex`].
pub fn resolve_projects_into_graph(
    snapshots: &[ManifestSnapshot],
    graph: &mut WorkGraph,
    projects_struct_idx: NodeIdx,
    ws_idx: NodeIdx,
) -> (OwnershipIndex, usize) {
    // 1. Index ancestor property sheets & workspace declarations by `(ecosystem, rel_dir)`.
    let mut inherited_versions: FxHashMap<(String, String), FxHashMap<String, String>> =
        FxHashMap::default();
    let mut inherited_props: FxHashMap<(String, String), FxHashMap<String, String>> =
        FxHashMap::default();

    for snap in snapshots {
        for decl in &snap.declarations {
            if matches!(decl.kind, ManifestKind::PropertySheet | ManifestKind::Workspace) {
                let effective_dir = if decl
                    .properties
                    .iter()
                    .any(|(k, v)| k.eq_ignore_ascii_case("catalog_root") && v.trim() == "..")
                {
                    snap.rel_dir
                        .rsplit_once('/')
                        .map(|(p, _)| p.to_owned())
                        .unwrap_or_default()
                } else {
                    snap.rel_dir.clone()
                };
                let key = (decl.ecosystem.to_ascii_lowercase(), effective_dir);
                let ver_map = inherited_versions.entry(key.clone()).or_default();
                for dep in &decl.dependencies {
                    if let Some(v) = &dep.version {
                        ver_map.insert(dep.name.to_ascii_lowercase(), v.clone());
                    }
                }
                let prop_map = inherited_props.entry(key).or_default();
                for (k, v) in &decl.properties {
                    prop_map.insert(k.to_ascii_lowercase(), v.clone());
                }
            }
        }
    }

    // 2. Materialize concrete `Project` and aggregator `Workspace` declarations.
    struct PendingLinks {
        proj_idx: NodeIdx,
        rel_dir: String,
        ecosystem: String,
        refs: Vec<ManifestProjectRef>,
    }

    struct PendingPackages {
        proj_idx: NodeIdx,
        eco_low: String,
        ecosystem: String,
        deps: Vec<ManifestDependency>,
        ancestor_vers: FxHashMap<String, String>,
    }

    // Collect sibling `packages.config` direct dependencies keyed by `(ecosystem_low, rel_dir)`
    // and `.sln` / aggregator workspace root directories for `$(SolutionDir)` macro expansion.
    let mut sibling_pkg_configs: FxHashMap<(String, String), Vec<ManifestDependency>> =
        FxHashMap::default();
    let mut workspace_dirs_by_eco: FxHashMap<String, Vec<String>> = FxHashMap::default();
    for snap in snapshots {
        let is_packages_config = snap
            .rel_path
            .rsplit('/')
            .next()
            .is_some_and(|f| f.eq_ignore_ascii_case("packages.config"));
        for decl in &snap.declarations {
            let eco_low = decl.ecosystem.to_ascii_lowercase();
            if is_packages_config && !decl.dependencies.is_empty() {
                sibling_pkg_configs
                    .entry((eco_low.clone(), snap.rel_dir.to_ascii_lowercase()))
                    .or_default()
                    .extend(decl.dependencies.iter().cloned());
            }
            if decl.kind == ManifestKind::Workspace || decl.is_aggregator {
                workspace_dirs_by_eco
                    .entry(eco_low)
                    .or_default()
                    .push(snap.rel_dir.clone());
            }
        }
    }

    let mut resolved_projects: Vec<ResolvedProject> = Vec::new();
    let mut pending_links: Vec<PendingLinks> = Vec::new();
    let mut pending_pkgs: Vec<PendingPackages> = Vec::new();
    let mut proj_by_manifest: FxHashMap<String, NodeIdx> = FxHashMap::default();
    let mut proj_by_dir: FxHashMap<String, NodeIdx> = FxHashMap::default();
    let mut proj_by_name: FxHashMap<(String, String), NodeIdx> = FxHashMap::default();

    // Count unique `(ecosystem, rel_dir, name)` non-aggregator projects so copied template names
    // (e.g. multiple services sharing `"name": "atstracker"` in `package.json`) are cleanly
    // disambiguated by their directory name, while multi-file project dirs (e.g. `*.tf`) stay merged.
    let mut unique_proj_dirs: rustc_hash::FxHashSet<(String, String, String)> =
        rustc_hash::FxHashSet::default();
    let mut decl_name_counts: FxHashMap<String, usize> = FxHashMap::default();
    for snap in snapshots {
        for decl in &snap.declarations {
            if decl.kind != ManifestKind::PropertySheet && !decl.is_aggregator {
                let name_low = decl.name.to_ascii_lowercase();
                if unique_proj_dirs.insert((
                    decl.ecosystem.to_ascii_lowercase(),
                    snap.rel_dir.to_ascii_lowercase(),
                    name_low.clone(),
                )) {
                    *decl_name_counts.entry(name_low).or_insert(0) += 1;
                }
            }
        }
    }

    for snap in snapshots {
        for decl in &snap.declarations {
            if decl.kind == ManifestKind::PropertySheet {
                continue;
            }
            let effective_name = if !decl.is_aggregator
                && decl_name_counts
                    .get(&decl.name.to_ascii_lowercase())
                    .copied()
                    .unwrap_or(0)
                    > 1
                && !snap.rel_dir.is_empty()
            {
                let dir_leaf = snap
                    .rel_dir
                    .trim_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or(&decl.name);
                if dir_leaf.is_empty() {
                    decl.name.clone()
                } else {
                    dir_leaf.to_owned()
                }
            } else {
                decl.name.clone()
            };
            let pid = ids::project_id(&decl.ecosystem, &snap.rel_dir, &effective_name);
            let eco_low = decl.ecosystem.to_ascii_lowercase();

            // Merge ancestor build properties (nearest ancestor wins, local overrides all).
            let mut merged_props = collect_ancestor_map(&inherited_props, &eco_low, &snap.rel_dir);
            for (k, v) in &decl.properties {
                merged_props.insert(k.to_ascii_lowercase(), v.clone());
            }
            let ancestor_vers = collect_ancestor_map(&inherited_versions, &eco_low, &snap.rel_dir);

            let target_framework = merged_props
                .get("targetframework")
                .or_else(|| merged_props.get("targetframeworks"))
                .cloned();
            let package_version = merged_props.get("version").cloned();

            let node = GraphNode::new(
                pid.clone(),
                effective_name.clone(),
                NodeData::Project(ProjectProps {
                    ecosystem: decl.ecosystem.clone(),
                    project_type: decl.project_type.clone(),
                    language: Some(decl.ecosystem.clone()),
                    role: decl.role.label().to_owned(),
                    manifest_path: Some(snap.rel_path.clone()),
                    package_name: decl.package_name.clone(),
                    package_version: package_version.clone(),
                    target_framework: target_framework.clone(),
                    is_test: decl.is_test,
                    is_aggregator: decl.is_aggregator,
                    layer: None,
                }),
            )
            .with_path(snap.rel_dir.clone())
            .with_file_path(snap.rel_path.clone());

            let (proj_node_idx, _) = graph.add_node_or_get(node);
            graph.add_edge(
                projects_struct_idx,
                proj_node_idx,
                RelationshipKind::Contains,
                EdgeData::None,
            );
            // Physical link: Project -[:LOCATED_IN]-> Folder / Workspace.
            let folder_target = if snap.rel_dir.is_empty() {
                ws_idx
            } else {
                graph
                    .get_by_id(&ids::folder_id(&snap.rel_dir))
                    .unwrap_or(ws_idx)
            };
            graph.add_edge(
                proj_node_idx,
                folder_target,
                RelationshipKind::LocatedIn,
                EdgeData::None,
            );

            proj_by_manifest.insert(snap.rel_path.to_ascii_lowercase(), proj_node_idx);
            if !decl.is_aggregator {
                proj_by_dir
                    .entry(snap.rel_dir.to_ascii_lowercase())
                    .or_insert(proj_node_idx);
                proj_by_name
                    .entry((eco_low.clone(), effective_name.to_ascii_lowercase()))
                    .or_insert(proj_node_idx);
                if let Some(pkg) = &decl.package_name {
                    proj_by_name
                        .entry((eco_low.clone(), pkg.to_ascii_lowercase()))
                        .or_insert(proj_node_idx);
                }
            }

            // Emit external `Package` dependencies with inherited Central Package Management / workspace versions.
            // Aggregator `Workspace` declarations (e.g. Cargo `[workspace.dependencies]`) act strictly as
            // version-inheritance catalogs (indexed in step 1) and do not directly depend on catalog packages.
            let mut pkg_names = Vec::with_capacity(decl.dependencies.len());
            if decl.kind != ManifestKind::Workspace {
                let mut combined_deps: Vec<ManifestDependency> =
                    Vec::with_capacity(decl.dependencies.len());
                let mut seen_dep_low: rustc_hash::FxHashSet<String> =
                    rustc_hash::FxHashSet::default();
                let mut push_resolved_dep = |d: ManifestDependency| {
                    let expanded = resolve_catalog_dependency(&d, &merged_props);
                    for item in expanded {
                        if seen_dep_low.insert(item.name.to_ascii_lowercase()) {
                            combined_deps.push(item);
                        }
                    }
                };
                for d in &decl.dependencies {
                    push_resolved_dep(d.clone());
                }
                if let Some(extra) =
                    sibling_pkg_configs.get(&(eco_low.clone(), snap.rel_dir.to_ascii_lowercase()))
                {
                    for d in extra {
                        push_resolved_dep(d.clone());
                    }
                }
                for dep in &combined_deps {
                    pkg_names.push(dep.name.to_ascii_lowercase());
                }
                pending_pkgs.push(PendingPackages {
                    proj_idx: proj_node_idx,
                    eco_low: eco_low.clone(),
                    ecosystem: decl.ecosystem.clone(),
                    deps: combined_deps,
                    ancestor_vers,
                });
            }

            if !decl.project_refs.is_empty() {
                pending_links.push(PendingLinks {
                    proj_idx: proj_node_idx,
                    rel_dir: snap.rel_dir.clone(),
                    ecosystem: eco_low,
                    refs: decl.project_refs.clone(),
                });
            }

            let pid_static = leak_or_match_parser_id(&snap.parser_id);
            if let Some(existing) = resolved_projects.iter_mut().find(|p| p.id == pid) {
                for p in pkg_names {
                    if !existing.packages.contains(&p) {
                        existing.packages.push(p);
                    }
                }
            } else {
                resolved_projects.push(ResolvedProject {
                    id: pid,
                    name: effective_name,
                    rel_dir: snap.rel_dir.clone(),
                    manifest_path: snap.rel_path.clone(),
                    ecosystem: decl.ecosystem.clone(),
                    project_type: decl.project_type.clone(),
                    role: decl.role,
                    is_test: decl.is_test,
                    is_aggregator: decl.is_aggregator,
                    parser_id: pid_static,
                    package_name: decl.package_name.clone(),
                    package_version,
                    target_framework,
                    packages: pkg_names,
                    graph_node: Some(proj_node_idx),
                    syntax_node: None,
                    semantic_node: None,
                });
            }
        }
    }

    let mut local_dep_edges = 0usize;
    for item in pending_pkgs {
        for dep in &item.deps {
            let dep_low = dep.name.to_ascii_lowercase();
            if let Some(&target_proj) = proj_by_name.get(&(item.eco_low.clone(), dep_low.clone()))
                && target_proj != item.proj_idx
            {
                if graph
                    .add_edge(item.proj_idx, target_proj, RelationshipKind::DependsOn, EdgeData::None)
                    .is_some()
                {
                    local_dep_edges += 1;
                }
                continue;
            }
            let resolved_ver = dep
                .version
                .clone()
                .or_else(|| item.ancestor_vers.get(&dep_low).cloned());
            let inherited = dep.is_workspace_inherited
                || (dep.version.is_none() && resolved_ver.is_some());

            let pkg_id = ids::package_id(&item.ecosystem, &dep.name);
            let (pkg_idx, _) = graph.add_node_or_get(GraphNode::new(
                pkg_id,
                dep.name.clone(),
                NodeData::Package(PackageProps {
                    ecosystem: item.ecosystem.clone(),
                    version: resolved_ver.clone(),
                    scope: dep.scope.clone(),
                    is_workspace_inherited: inherited,
                }),
            ));
            graph.add_edge(
                item.proj_idx,
                pkg_idx,
                RelationshipKind::DependsOn,
                EdgeData::Dependency(DependencyEdgeProps {
                    version: resolved_ver,
                    scope: dep.scope.clone(),
                    is_workspace_inherited: inherited,
                }),
            );
        }
    }

    // 3. Link local project-to-project references and workspace members.
    for item in pending_links {
        let sln_dir = nearest_workspace_dir(
            workspace_dirs_by_eco.get(&item.ecosystem).map(Vec::as_slice),
            &item.rel_dir,
        );
        for pref in item.refs {
            let expanded = expand_msbuild_path_macros(&pref.target_path, sln_dir, &item.rel_dir);
            let joined = if expanded.starts_with('/') {
                expanded.trim_start_matches('/').to_ascii_lowercase()
            } else {
                join_relative_path(&item.rel_dir, &expanded).to_ascii_lowercase()
            };
            let target = proj_by_manifest
                .get(&joined)
                .or_else(|| proj_by_dir.get(&joined))
                .or_else(|| {
                    proj_by_name.get(&(item.ecosystem.clone(), pref.target_path.to_ascii_lowercase()))
                })
                .copied();
            if let Some(target_idx) = target
                && target_idx != item.proj_idx
            {
                let rel = if pref.is_workspace_member {
                    RelationshipKind::Contains
                } else {
                    RelationshipKind::DependsOn
                };
                if graph.add_edge(item.proj_idx, target_idx, rel, EdgeData::None).is_some() {
                    local_dep_edges += 1;
                }
            }
        }
    }

    (OwnershipIndex::build(resolved_projects), local_dep_edges)
}

fn resolve_catalog_dependency(
    dep: &ManifestDependency,
    props: &FxHashMap<String, String>,
) -> Vec<ManifestDependency> {
    let low = dep.name.to_ascii_lowercase();
    let Some(alias) = low.strip_prefix("libs.") else {
        return vec![dep.clone()];
    };
    if let Some(bundle_name) = alias.strip_prefix("bundles.")
        && let Some(members) = props.get(&format!("catalog_bundle:{bundle_name}"))
    {
        let mut out = Vec::new();
        for m in members.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(entry) = props.get(&format!("catalog:{m}")) {
                out.push(catalog_entry_to_dep(entry, dep));
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    if let Some(entry) = props.get(&format!("catalog:{alias}")) {
        return vec![catalog_entry_to_dep(entry, dep)];
    }
    vec![dep.clone()]
}

fn catalog_entry_to_dep(entry: &str, orig: &ManifestDependency) -> ManifestDependency {
    let mut parts = entry.splitn(3, ':');
    let (name, ver) = match (parts.next(), parts.next()) {
        (Some(g), Some(a)) => (
            format!("{g}:{a}"),
            parts.next().filter(|v| !v.is_empty()).map(str::to_owned),
        ),
        _ => (entry.to_owned(), None),
    };
    ManifestDependency {
        name,
        version: ver.or_else(|| orig.version.clone()),
        scope: orig.scope.clone(),
        is_workspace_inherited: true,
    }
}

fn nearest_workspace_dir<'a>(ws_dirs: Option<&'a [String]>, rel_dir: &str) -> &'a str {
    let Some(dirs) = ws_dirs else {
        return "";
    };
    let rel_low = rel_dir.to_ascii_lowercase();
    dirs.iter()
        .filter(|d| {
            d.is_empty()
                || rel_low == d.to_ascii_lowercase()
                || rel_low.starts_with(&format!("{}/", d.to_ascii_lowercase()))
        })
        .max_by_key(|d| d.len())
        .map(String::as_str)
        .unwrap_or("")
}

/// Expands MSBuild `$(SolutionDir)` / `$(MSBuildThisFileDirectory)` / `$(MSBuildProjectDirectory)`
/// path macros into workspace-relative paths (prefixed with `/` when rooted at workspace root).
fn expand_msbuild_path_macros(raw_ref: &str, sln_dir: &str, project_dir: &str) -> String {
    let normalized = raw_ref.replace('\\', "/");
    for (macro_tok, base) in [
        ("$(SolutionDir)", sln_dir),
        ("$(MSBuildThisFileDirectory)", project_dir),
        ("$(MSBuildProjectDirectory)", project_dir),
    ] {
        if let Some(idx) = normalized.to_ascii_lowercase().find(&macro_tok.to_ascii_lowercase()) {
            let rest = normalized[idx + macro_tok.len()..].trim_start_matches('/');
            return if base.is_empty() {
                format!("/{rest}")
            } else {
                format!("/{base}/{rest}")
            };
        }
    }
    normalized
}

fn collect_ancestor_map(
    by_dir: &FxHashMap<(String, String), FxHashMap<String, String>>,
    ecosystem_low: &str,
    rel_dir: &str,
) -> FxHashMap<String, String> {
    let mut dirs: Vec<&str> = Vec::new();
    let mut cur = rel_dir;
    loop {
        dirs.push(cur);
        if cur.is_empty() {
            break;
        }
        cur = match cur.rsplit_once('/') {
            Some((p, _)) => p,
            None => "",
        };
    }
    // Apply from root down to nearest ancestor so closer sheets override farther ones.
    let mut merged = FxHashMap::default();
    for d in dirs.into_iter().rev() {
        if let Some(map) = by_dir.get(&(ecosystem_low.to_owned(), d.to_owned())) {
            for (k, v) in map {
                merged.insert(k.clone(), v.clone());
            }
        }
    }
    merged
}

/// Resolves `../` and `./` segments relative to `base_dir` without touching `std::fs`.
pub fn join_relative_path(base_dir: &str, rel_ref: &str) -> String {
    let cleaned_ref = rel_ref.replace('\\', "/");
    let mut parts: Vec<&str> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir.split('/').filter(|s| !s.is_empty()).collect()
    };
    for seg in cleaned_ref.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    normalize_rel_path(&parts.join("/"))
}

fn map_role_hint(hint: ProjectRoleHint, is_test: bool) -> NodeKind {
    if is_test {
        return NodeKind::TestSuite;
    }
    match hint {
        ProjectRoleHint::Service => NodeKind::Service,
        ProjectRoleHint::Library => NodeKind::Library,
        ProjectRoleHint::Application | ProjectRoleHint::Frontend => NodeKind::App,
        ProjectRoleHint::Cli | ProjectRoleHint::Tool => NodeKind::CliTool,
        ProjectRoleHint::TestSuite => NodeKind::TestSuite,
        ProjectRoleHint::Infrastructure | ProjectRoleHint::Unknown => NodeKind::Project,
    }
}

fn scope_label(scope: DependencyScope) -> &'static str {
    match scope {
        DependencyScope::Runtime => "runtime",
        DependencyScope::Dev => "dev",
        DependencyScope::Build => "build",
        DependencyScope::Optional => "optional",
        DependencyScope::Peer => "peer",
        DependencyScope::Test => "test",
    }
}

fn file_stem(rel_path: &str) -> &str {
    let fname = rel_path.rsplit('/').next().unwrap_or(rel_path);
    fname.rsplit_once('.').map(|(s, _)| s).unwrap_or(fname)
}

fn non_empty_or_stem(raw: &str, rel_path: &str) -> String {
    if raw.is_empty() {
        file_stem(rel_path).to_owned()
    } else {
        raw.to_owned()
    }
}

fn non_empty_or(raw: &str, fallback: &str) -> String {
    if raw.is_empty() {
        fallback.to_owned()
    } else {
        raw.to_owned()
    }
}

fn non_empty_opt(raw: &str) -> Option<String> {
    if raw.is_empty() {
        None
    } else {
        Some(raw.to_owned())
    }
}

/// Resolves a dynamic snapshot parser ID string to a `'static` [`ParserId`] using a bounded
/// process-wide intern table (at most ~60 distinct parser IDs ever exist).
pub(crate) fn leak_or_match_parser_id(id: &str) -> ParserId {
    use std::sync::{LazyLock, RwLock};
    static INTERN: LazyLock<RwLock<FxHashMap<&'static str, ParserId>>> =
        LazyLock::new(|| RwLock::new(FxHashMap::default()));
    if let Ok(guard) = INTERN.read()
        && let Some(&pid) = guard.get(id)
    {
        return pid;
    }
    if let Ok(mut guard) = INTERN.write() {
        if let Some(&pid) = guard.get(id) {
            return pid;
        }
        let leaked: &'static str = Box::leak(id.to_owned().into_boxed_str());
        let pid = ParserId(leaked);
        guard.insert(leaked, pid);
        return pid;
    }
    ParserId("unknown")
}
