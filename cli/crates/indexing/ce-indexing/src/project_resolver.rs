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
                is_dev_or_test: matches!(*scope, DependencyScope::Test | DependencyScope::Dev),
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
                is_workspace_member: !matches!(
                    kind,
                    ProjectRefKind::ProjectRef | ProjectRefKind::ExcludeGlob
                ) && (default_member
                    || matches!(kind, ProjectRefKind::SolutionMember | ProjectRefKind::WorkspaceGlob)),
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
struct AncestorManifestIndex {
    inherited_versions: FxHashMap<(String, String), FxHashMap<String, String>>,
    inherited_props: FxHashMap<(String, String), FxHashMap<String, String>>,
    sibling_pkg_configs: FxHashMap<(String, String), Vec<ManifestDependency>>,
    workspace_dirs_by_eco: FxHashMap<String, Vec<String>>,
}

struct ManifestPrecedenceIndex {
    decl_name_counts: FxHashMap<String, usize>,
    dir_leaf_counts: FxHashMap<String, usize>,
    concrete_dirs: rustc_hash::FxHashSet<(String, String)>,
    separate_manifest_dirs: rustc_hash::FxHashSet<(String, String)>,
    concrete_non_hier_dirs: rustc_hash::FxHashSet<(String, String)>,
    hier_root_dirs: rustc_hash::FxHashSet<(String, String)>,
    absorbed_hier_deps: FxHashMap<(String, String), Vec<ManifestDependency>>,
    absorbed_hier_refs: FxHashMap<(String, String), Vec<(String, ManifestProjectRef)>>,
    wrangler_dirs: rustc_hash::FxHashSet<String>,
    js_ts_dirs: rustc_hash::FxHashSet<String>,
    js_workspace_dirs: rustc_hash::FxHashSet<String>,
    absorbed_wrangler_deps: FxHashMap<String, Vec<ManifestDependency>>,
    concrete_js_dirs: Vec<String>,
    has_child_js_proj: bool,
    colocated_ws_refs: FxHashMap<(String, String), Vec<ManifestProjectRef>>,
    cf_root_dirs: rustc_hash::FxHashSet<String>,
    cf_box_dirs: rustc_hash::FxHashSet<String>,
}

struct PendingPackages {
    proj_idx: NodeIdx,
    eco_low: String,
    ecosystem: String,
    is_test: bool,
    deps: Vec<ManifestDependency>,
    ancestor_vers: FxHashMap<String, String>,
}

fn index_ancestor_manifests(snapshots: &[ManifestSnapshot]) -> AncestorManifestIndex {
    let mut inherited_versions: FxHashMap<(String, String), FxHashMap<String, String>> =
        FxHashMap::default();
    let mut inherited_props: FxHashMap<(String, String), FxHashMap<String, String>> =
        FxHashMap::default();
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
            if matches!(decl.kind, ManifestKind::PropertySheet | ManifestKind::Workspace)
                || decl.is_aggregator
            {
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
                let key = (eco_low.clone(), effective_dir);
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

    AncestorManifestIndex {
        inherited_versions,
        inherited_props,
        sibling_pkg_configs,
        workspace_dirs_by_eco,
    }
}

fn decl_hierarchy_role(decl: &ParsedManifestData) -> Option<&str> {
    decl.properties
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("hierarchy_role"))
        .map(|(_, v)| v.as_str())
}

fn decl_rel_dir<'a>(decl: &'a ParsedManifestData, snap_rel_dir: &'a str) -> &'a str {
    decl.properties
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("project_dir"))
        .map(|(_, v)| v.as_str())
        .filter(|v| !v.is_empty())
        .unwrap_or(snap_rel_dir)
}

fn decl_has_prop_true(decl: &ParsedManifestData, key: &str) -> bool {
    decl.properties
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case(key) && v.eq_ignore_ascii_case("true"))
}

fn has_strict_ancestor_in(
    dir_low: &str,
    min_root_low: &str,
    dirs: &rustc_hash::FxHashSet<String>,
) -> bool {
    if dir_low.is_empty() || dir_low == min_root_low {
        return false;
    }
    let mut cur = dir_low;
    loop {
        match cur.rsplit_once('/') {
            Some((parent, _)) => {
                if !min_root_low.is_empty() && parent.len() < min_root_low.len() {
                    return false;
                }
                if dirs.contains(parent) {
                    return true;
                }
                if parent == min_root_low {
                    return false;
                }
                cur = parent;
            }
            None => {
                return min_root_low.is_empty() && dirs.contains("");
            }
        }
    }
}

fn enclosing_git_root<'a>(dir_low: &str, git_repo_dirs_low: &'a [String]) -> &'a str {
    let mut best: &str = "";
    for r in git_repo_dirs_low {
        if r.is_empty() {
            continue;
        }
        let matches = dir_low == r.as_str()
            || (dir_low.len() > r.len()
                && dir_low.starts_with(r.as_str())
                && dir_low.as_bytes().get(r.len()) == Some(&b'/'));
        if matches && r.len() > best.len() {
            best = r.as_str();
        }
    }
    best
}

/// Finds the outermost strict ancestor directory within `min_root_low` that hosts a
/// hierarchical root/aggregatable manifest of the same ecosystem.
fn find_absorbed_hierarchy_parent(
    eco_low: &str,
    dir_low: &str,
    min_root_low: &str,
    hier_root_dirs: &rustc_hash::FxHashSet<(String, String)>,
) -> Option<String> {
    if dir_low.is_empty() || dir_low == min_root_low {
        return None;
    }
    let mut ancestors: Vec<&str> = Vec::new();
    let mut cur = dir_low;
    loop {
        match cur.rsplit_once('/') {
            Some((parent, _)) => {
                if !min_root_low.is_empty() && parent.len() < min_root_low.len() {
                    break;
                }
                ancestors.push(parent);
                if parent == min_root_low {
                    break;
                }
                cur = parent;
            }
            None => {
                if min_root_low.is_empty() {
                    ancestors.push("");
                }
                break;
            }
        }
    }
    // Check outermost ancestor first so multi-level trees collapse into one root project.
    for anc in ancestors.into_iter().rev() {
        if hier_root_dirs.contains(&(eco_low.to_owned(), anc.to_owned())) {
            return Some(anc.to_owned());
        }
    }
    None
}

fn build_manifest_precedence_index(
    snapshots: &[ManifestSnapshot],
    git_repo_dirs_low: &[String],
) -> ManifestPrecedenceIndex {
    let mut unique_proj_dirs: rustc_hash::FxHashSet<(String, String, String)> =
        rustc_hash::FxHashSet::default();
    let mut distinct_non_agg_dirs: rustc_hash::FxHashSet<String> =
        rustc_hash::FxHashSet::default();
    let mut decl_name_counts: FxHashMap<String, usize> = FxHashMap::default();
    let mut dir_leaf_counts: FxHashMap<String, usize> = FxHashMap::default();
    let mut concrete_dirs: rustc_hash::FxHashSet<(String, String)> =
        rustc_hash::FxHashSet::default();
    let mut separate_manifest_dirs: rustc_hash::FxHashSet<(String, String)> =
        rustc_hash::FxHashSet::default();
    let mut concrete_non_hier_dirs: rustc_hash::FxHashSet<(String, String)> =
        rustc_hash::FxHashSet::default();
    let mut hier_root_dirs: rustc_hash::FxHashSet<(String, String)> =
        rustc_hash::FxHashSet::default();
    let mut absorbed_hier_deps: FxHashMap<(String, String), Vec<ManifestDependency>> =
        FxHashMap::default();
    let mut absorbed_hier_refs: FxHashMap<(String, String), Vec<(String, ManifestProjectRef)>> =
        FxHashMap::default();
    let mut wrangler_dirs: rustc_hash::FxHashSet<String> = rustc_hash::FxHashSet::default();
    let mut js_ts_dirs: rustc_hash::FxHashSet<String> = rustc_hash::FxHashSet::default();
    let mut js_workspace_dirs: rustc_hash::FxHashSet<String> = rustc_hash::FxHashSet::default();
    let mut absorbed_wrangler_deps: FxHashMap<String, Vec<ManifestDependency>> = FxHashMap::default();
    let mut cf_root_dirs: rustc_hash::FxHashSet<String> = rustc_hash::FxHashSet::default();
    let mut cf_box_dirs: rustc_hash::FxHashSet<String> = rustc_hash::FxHashSet::default();

    for snap in snapshots {
        let snap_dir_low = snap.rel_dir.trim_matches('/').to_ascii_lowercase();
        if snap.parser_id == "js.wrangler" {
            wrangler_dirs.insert(snap_dir_low.clone());
        }
        if snap.rel_path.to_ascii_lowercase().ends_with("tsconfig.json") {
            js_ts_dirs.insert(snap_dir_low.clone());
        }
        for decl in &snap.declarations {
            let eco_low = decl.ecosystem.to_ascii_lowercase();
            let dir_low = decl_rel_dir(decl, &snap.rel_dir)
                .trim_matches('/')
                .to_ascii_lowercase();
            if decl.kind == ManifestKind::Project && !decl.is_aggregator {
                concrete_dirs.insert((eco_low.clone(), dir_low.clone()));
                if dir_low == snap_dir_low {
                    separate_manifest_dirs.insert((eco_low.clone(), snap_dir_low.clone()));
                }
                if let Some(role) = decl_hierarchy_role(decl) {
                    if role == "root" || role == "aggregatable" {
                        hier_root_dirs.insert((eco_low.clone(), dir_low.clone()));
                    }
                } else if !decl.is_test {
                    concrete_non_hier_dirs.insert((eco_low.clone(), dir_low.clone()));
                }
                if eco_low == "js" && decl.project_type.eq_ignore_ascii_case("typescript") {
                    js_ts_dirs.insert(dir_low.clone());
                }
                if eco_low == "coldfusion" && !decl.is_test {
                    if is_cf_box_decl(decl) {
                        cf_box_dirs.insert(dir_low.clone());
                        cf_root_dirs.insert(dir_low.clone());
                    } else if !decl_has_prop_true(decl, "cf_minimal_app") {
                        cf_root_dirs.insert(dir_low.clone());
                    }
                }
            }
            if decl.kind == ManifestKind::Workspace && eco_low == "js" {
                js_workspace_dirs.insert(dir_low.clone());
            }
        }
    }

    for snap in snapshots {
        let snap_dir_low = snap.rel_dir.trim_matches('/').to_ascii_lowercase();
        let min_root_low = enclosing_git_root(&snap_dir_low, git_repo_dirs_low);
        let is_absorbed_wrangler = find_absorbed_wrangler_parent(&snap.rel_dir, &wrangler_dirs).is_some();
        for decl in &snap.declarations {
            let eco_low = decl.ecosystem.to_ascii_lowercase();
            let dir_low = decl_rel_dir(decl, &snap.rel_dir)
                .trim_matches('/')
                .to_ascii_lowercase();
            let is_absorbed_hier = decl.kind == ManifestKind::Project
                && !decl.is_aggregator
                && decl_hierarchy_role(decl) == Some("aggregatable")
                && !concrete_non_hier_dirs.contains(&(eco_low.clone(), dir_low.clone()))
                && find_absorbed_hierarchy_parent(&eco_low, &dir_low, min_root_low, &hier_root_dirs)
                    .is_some();
            // Do not let suppressed manifests pollute `decl_name_counts` / `dir_leaf_counts`.
            if is_absorbed_hier || (eco_low == "js" && is_absorbed_wrangler) {
                continue;
            }
            if eco_low == "python"
                && !decl.is_aggregator
                && concrete_dirs.contains(&("js".to_owned(), dir_low.clone()))
                && js_ts_dirs.contains(&dir_low)
            {
                continue;
            }
            if decl.kind != ManifestKind::PropertySheet && !decl.is_aggregator {
                let name_low = decl.name.to_ascii_lowercase();
                if unique_proj_dirs.insert((eco_low.clone(), dir_low.clone(), name_low.clone())) {
                    *decl_name_counts.entry(name_low).or_insert(0) += 1;
                }
                if !dir_low.is_empty() && distinct_non_agg_dirs.insert(dir_low.clone()) {
                    let leaf = dir_low
                        .trim_matches('/')
                        .rsplit('/')
                        .next()
                        .unwrap_or("")
                        .to_owned();
                    if !leaf.is_empty() {
                        *dir_leaf_counts.entry(leaf).or_insert(0) += 1;
                    }
                }
            }
        }
    }

    for snap in snapshots {
        let dir_low = snap.rel_dir.trim_matches('/').to_ascii_lowercase();
        let min_root_low = enclosing_git_root(&dir_low, git_repo_dirs_low);
        if let Some(parent_wrangler) = find_absorbed_wrangler_parent(&snap.rel_dir, &wrangler_dirs)
        {
            for decl in &snap.declarations {
                if decl.ecosystem.to_ascii_lowercase() == "js" {
                    absorbed_wrangler_deps
                        .entry(parent_wrangler.clone())
                        .or_default()
                        .extend(decl.dependencies.iter().cloned());
                }
            }
        }
        for decl in &snap.declarations {
            if decl.kind != ManifestKind::Project
                || decl.is_aggregator
                || decl_hierarchy_role(decl) != Some("aggregatable")
            {
                continue;
            }
            let eco_low = decl.ecosystem.to_ascii_lowercase();
            if concrete_non_hier_dirs.contains(&(eco_low.clone(), dir_low.clone())) {
                continue;
            }
            if let Some(parent_dir_low) =
                find_absorbed_hierarchy_parent(&eco_low, &dir_low, min_root_low, &hier_root_dirs)
            {
                let key = (eco_low, parent_dir_low);
                if !decl.dependencies.is_empty() {
                    absorbed_hier_deps
                        .entry(key.clone())
                        .or_default()
                        .extend(decl.dependencies.iter().cloned());
                }
                if !decl.project_refs.is_empty() {
                    let entry = absorbed_hier_refs.entry(key).or_default();
                    for pref in &decl.project_refs {
                        entry.push((snap.rel_dir.clone(), pref.clone()));
                    }
                }
            }
        }
    }

    let concrete_js_dirs: Vec<String> = concrete_dirs
        .iter()
        .filter(|(e, _)| e == "js")
        .map(|(_, d)| d.clone())
        .collect();
    let has_child_js_proj = concrete_js_dirs.iter().any(|d| !d.is_empty());

    let mut colocated_ws_refs: FxHashMap<(String, String), Vec<ManifestProjectRef>> =
        FxHashMap::default();
    for snap in snapshots {
        for decl in &snap.declarations {
            if decl.kind == ManifestKind::Workspace
                && decl.project_refs.iter().any(|r| !r.is_workspace_member)
            {
                let key = (
                    decl.ecosystem.to_ascii_lowercase(),
                    snap.rel_dir.to_ascii_lowercase(),
                );
                if concrete_dirs.contains(&key) {
                    colocated_ws_refs
                        .entry(key)
                        .or_default()
                        .extend(decl.project_refs.iter().cloned());
                }
            }
        }
    }

    ManifestPrecedenceIndex {
        decl_name_counts,
        dir_leaf_counts,
        concrete_dirs,
        separate_manifest_dirs,
        concrete_non_hier_dirs,
        hier_root_dirs,
        absorbed_hier_deps,
        absorbed_hier_refs,
        wrangler_dirs,
        js_ts_dirs,
        js_workspace_dirs,
        absorbed_wrangler_deps,
        concrete_js_dirs,
        has_child_js_proj,
        colocated_ws_refs,
        cf_root_dirs,
        cf_box_dirs,
    }
}

fn extract_tsconfig_path_refs(
    merged_props: &FxHashMap<String, String>,
    rel_dir: &str,
) -> Vec<ManifestProjectRef> {
    let mut out = Vec::new();
    for (k, v) in merged_props {
        if k.starts_with("path:") {
            let raw_v = v.trim();
            let is_parent_rel = raw_v.starts_with("../");
            let target_dir = raw_v
                .trim_start_matches("./")
                .trim_end_matches("/*")
                .trim_end_matches('*')
                .trim_matches('/');
            let clean_dir = target_dir
                .rsplit_once('/')
                .filter(|(_, file)| file.contains('.'))
                .map(|(d, _)| d)
                .unwrap_or(target_dir);
            if !clean_dir.is_empty() && clean_dir != rel_dir {
                let target_path = if is_parent_rel {
                    clean_dir.to_owned()
                } else {
                    format!("/{clean_dir}")
                };
                out.push(ManifestProjectRef {
                    target_path,
                    alias: None,
                    is_workspace_member: false,
                });
            }
        }
    }
    out
}

struct MaterializedPackages {
    local_dep_edges: usize,
    non_dev_local_deps: rustc_hash::FxHashSet<(NodeIdx, NodeIdx)>,
    dev_local_deps: rustc_hash::FxHashSet<(NodeIdx, NodeIdx)>,
}

fn materialize_pending_packages(
    pending_pkgs: Vec<PendingPackages>,
    proj_by_name: &FxHashMap<(String, String), NodeIdx>,
    graph: &mut WorkGraph,
) -> MaterializedPackages {
    let mut local_dep_edges = 0usize;
    let mut non_dev_local_deps: rustc_hash::FxHashSet<(NodeIdx, NodeIdx)> =
        rustc_hash::FxHashSet::default();
    let mut dev_local_deps: rustc_hash::FxHashSet<(NodeIdx, NodeIdx)> =
        rustc_hash::FxHashSet::default();

    for item in pending_pkgs {
        for dep in &item.deps {
            let dep_low = dep.name.to_ascii_lowercase();
            let is_dev_dep = !item.is_test
                && dep
                    .scope
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case("dev"));
            if let Some(&target_proj) = proj_by_name.get(&(item.eco_low.clone(), dep_low.clone()))
                && target_proj != item.proj_idx
            {
                if is_dev_dep {
                    dev_local_deps.insert((item.proj_idx, target_proj));
                } else {
                    non_dev_local_deps.insert((item.proj_idx, target_proj));
                    if graph
                        .add_edge(
                            item.proj_idx,
                            target_proj,
                            RelationshipKind::DependsOn,
                            EdgeData::None,
                        )
                        .is_some()
                    {
                        local_dep_edges += 1;
                    }
                    continue;
                }
            }
            let resolved_ver = dep
                .version
                .clone()
                .or_else(|| item.ancestor_vers.get(&dep_low).cloned());
            let inherited =
                dep.is_workspace_inherited || (dep.version.is_none() && resolved_ver.is_some());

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
                    ..Default::default()
                }),
            );
        }
    }

    MaterializedPackages {
        local_dep_edges,
        non_dev_local_deps,
        dev_local_deps,
    }
}

pub fn resolve_projects_into_graph(
    snapshots: &[ManifestSnapshot],
    graph: &mut WorkGraph,
    projects_struct_idx: NodeIdx,
    ws_idx: NodeIdx,
) -> (OwnershipIndex, usize) {
    resolve_projects_into_graph_with_repos(snapshots, &[], graph, projects_struct_idx, ws_idx)
}

pub fn resolve_projects_into_graph_with_repos(
    snapshots: &[ManifestSnapshot],
    git_repo_dirs: &[String],
    graph: &mut WorkGraph,
    projects_struct_idx: NodeIdx,
    ws_idx: NodeIdx,
) -> (OwnershipIndex, usize) {
    let git_repo_dirs_low: Vec<String> = git_repo_dirs
        .iter()
        .map(|d| d.trim_matches('/').to_ascii_lowercase())
        .collect();

    // 1. Index ancestor property sheets, sibling configs, and workspace declarations.
    let AncestorManifestIndex {
        inherited_versions,
        inherited_props,
        sibling_pkg_configs,
        workspace_dirs_by_eco,
    } = index_ancestor_manifests(snapshots);

    // 2. Compute multi-manifest precedence, hierarchical root absorption, co-located workspace refs, and name counts.
    let ManifestPrecedenceIndex {
        decl_name_counts,
        dir_leaf_counts,
        concrete_dirs,
        separate_manifest_dirs,
        concrete_non_hier_dirs,
        hier_root_dirs,
        mut absorbed_hier_deps,
        mut absorbed_hier_refs,
        wrangler_dirs,
        js_ts_dirs,
        js_workspace_dirs,
        absorbed_wrangler_deps,
        concrete_js_dirs,
        has_child_js_proj,
        mut colocated_ws_refs,
        cf_root_dirs,
        cf_box_dirs,
    } = build_manifest_precedence_index(snapshots, &git_repo_dirs_low);

    struct PendingLinks {
        proj_idx: NodeIdx,
        rel_dir: String,
        parent_root_dir: String,
        ecosystem: String,
        refs: Vec<ManifestProjectRef>,
    }

    let mut resolved_projects: Vec<ResolvedProject> = Vec::new();
    let mut pending_links: Vec<PendingLinks> = Vec::new();
    let mut pending_pkgs: Vec<PendingPackages> = Vec::new();
    let mut proj_by_manifest: FxHashMap<String, NodeIdx> = FxHashMap::default();
    let mut proj_by_dir: FxHashMap<String, NodeIdx> = FxHashMap::default();
    let mut proj_by_eco_dir: FxHashMap<(String, String), NodeIdx> = FxHashMap::default();
    let mut proj_by_name: FxHashMap<(String, String), NodeIdx> = FxHashMap::default();

    // Collect explicit workspace member declarations (e.g. package.json `workspaces`, pnpm-workspace.yaml, Cargo `[workspace].members`)
    // so non-member manifests inside a workspace root (such as fixtures, templates, or standalone samples) are excluded strictly by descriptor.
    let ws_scopes = collect_workspace_member_scopes(snapshots);

    let ws_name = graph.node(ws_idx).name.clone();
    for snap in snapshots {
        let snap_dir_low = snap.rel_dir.trim_matches('/').to_ascii_lowercase();
        let min_root_low = enclosing_git_root(&snap_dir_low, &git_repo_dirs_low);
        let is_absorbed_wrangler = find_absorbed_wrangler_parent(&snap.rel_dir, &wrangler_dirs).is_some();
        for decl in &snap.declarations {
            if decl.kind == ManifestKind::PropertySheet {
                continue;
            }
            let eff_rel_dir = decl_rel_dir(decl, &snap.rel_dir);
            let eff_dir_low = eff_rel_dir.trim_matches('/').to_ascii_lowercase();
            let eco_low = decl.ecosystem.to_ascii_lowercase();
            let is_root_js_ws_aggregator = eco_low == "js"
                && eff_dir_low == min_root_low
                && has_child_js_proj
                && js_workspace_dirs.contains(&eff_dir_low)
                && !matches!(
                    decl.role,
                    NodeKind::Service | NodeKind::App | NodeKind::Worker | NodeKind::CliTool
                );
            // Skip workspace / solution / root-workspace aggregator declarations from emitting an
            // extra `NodeKind::Project` node; their `inherited_versions`, `inherited_props`,
            // `workspace_dirs_by_eco` (`$(SolutionDir)`), and `ws_scopes` were already indexed above.
            if decl.kind == ManifestKind::Workspace || decl.is_aggregator || is_root_js_ws_aggregator {
                continue;
            }
            if eff_rel_dir != snap.rel_dir
                && separate_manifest_dirs.contains(&(eco_low.clone(), eff_dir_low.clone()))
            {
                continue;
            }
            // Absorb nested ColdFusion `Application.cfc`/`Application.cfm` sub-components when
            // enclosed by a root ColdFusion `box.json`/app project or residing under test/docs/example dirs.
            if eco_low == "coldfusion"
                && !is_cf_box_decl(decl)
                && decl.project_type.eq_ignore_ascii_case("coldfusion")
            {
                let enclosed_by_cf_root = cf_box_dirs.contains(&eff_dir_low)
                    || has_strict_ancestor_in(&eff_dir_low, min_root_low, &cf_root_dirs);
                let is_nested_non_app = !eff_dir_low.is_empty()
                    && (decl.is_test
                        || decl_has_prop_true(decl, "cf_minimal_app")
                        || ce_semantics::is_generic_test_dir(eff_rel_dir)
                        || ce_semantics::is_docs_or_example_dir(eff_rel_dir));
                if enclosed_by_cf_root || is_nested_non_app {
                    continue;
                }
            }
            // Aggregate hierarchical child manifests (e.g. leaf Terragrunt units) into their root project.
            if decl.kind == ManifestKind::Project
                && !decl.is_aggregator
                && decl_hierarchy_role(decl) == Some("aggregatable")
                && !concrete_non_hier_dirs.contains(&(eco_low.clone(), eff_dir_low.clone()))
                && find_absorbed_hierarchy_parent(
                    &eco_low,
                    &eff_dir_low,
                    min_root_low,
                    &hier_root_dirs,
                )
                .is_some()
            {
                continue;
            }
            // Respect explicit workspace `members` descriptor: check the nearest enclosing
            // workspace scope (so multi-level Maven/Cargo/pnpm hierarchies like root -> admin -> admin-web
            // evaluate `admin/admin-web` against `admin/pom.xml` rather than root `pom.xml`).
            if decl.kind == ManifestKind::Project && !decl.is_aggregator {
                let nearest_ws = ws_scopes
                    .iter()
                    .filter(|ws| {
                        ws.ecosystem == eco_low
                            && eff_dir_low != ws.ws_dir
                            && (ws.ws_dir.is_empty()
                                || eff_dir_low.starts_with(&format!("{}/", ws.ws_dir)))
                    })
                    .max_by_key(|ws| ws.ws_dir.len());
                if let Some(ws) = nearest_ws
                    && !ws
                        .member_patterns
                        .iter()
                        .any(|pat| workspace_member_glob_matches(pat, &eff_dir_low))
                {
                    continue;
                }
            }
            if eco_low == "js" && is_absorbed_wrangler {
                continue;
            }
            if eco_low == "js"
                && !decl.is_aggregator
                && is_nested_src_manifest(&eff_dir_low, &concrete_js_dirs)
            {
                continue;
            }
            if eco_low == "python"
                && !decl.is_aggregator
                && concrete_dirs.contains(&("js".to_owned(), eff_dir_low.clone()))
                && js_ts_dirs.contains(&eff_dir_low)
            {
                continue;
            }
            let base_name = if ce_semantics::typed_bridge::is_placeholder_project_name(&decl.name) {
                let dir_leaf = eff_rel_dir
                    .trim_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or("");
                if !dir_leaf.is_empty() {
                    dir_leaf.to_owned()
                } else if !ws_name.is_empty() {
                    ws_name.clone()
                } else {
                    decl.name.clone()
                }
            } else {
                decl.name.clone()
            };
            let raw_effective_name = if !decl.is_aggregator
                && decl_name_counts
                    .get(&decl.name.to_ascii_lowercase())
                    .copied()
                    .unwrap_or(0)
                    > 1
                && !eff_rel_dir.is_empty()
            {
                let dir_leaf = eff_rel_dir
                    .trim_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or(&base_name);
                if dir_leaf.is_empty() {
                    base_name
                } else {
                    dir_leaf.to_owned()
                }
            } else {
                base_name
            };
            let eff_is_test = decl.is_test
                || (!eff_rel_dir.is_empty()
                    && (ce_semantics::is_generic_test_dir(eff_rel_dir)
                        || is_test_or_sample_project_name(&raw_effective_name)))
                || decl.dependencies.iter().any(|d| {
                    let low = d.name.to_ascii_lowercase();
                    low == "benchmarkdotnet" || low == "com.android.test"
                });
            let effective_name = refine_js_project_display_name(
                decl,
                eff_rel_dir,
                &snap.parser_id,
                &eff_dir_low,
                &ws_name,
                &raw_effective_name,
                eff_is_test,
                &dir_leaf_counts,
                &decl_name_counts,
                &concrete_js_dirs,
            );
            let eff_is_aggregator = decl.is_aggregator
                || (eco_low == "js"
                    && has_child_js_proj
                    && js_workspace_dirs.contains(&eff_dir_low)
                    && !matches!(
                        decl.role,
                        NodeKind::Service | NodeKind::App | NodeKind::Worker | NodeKind::CliTool
                    ));
            let eff_role = if eff_is_test {
                NodeKind::TestSuite
            } else {
                decl.role
            };
            let pid = ids::project_id(&decl.ecosystem, eff_rel_dir, &effective_name);

            // Merge ancestor build properties (nearest ancestor wins, local overrides all).
            let mut merged_props = collect_ancestor_map(&inherited_props, &eco_low, eff_rel_dir);
            for (k, v) in &decl.properties {
                merged_props.insert(k.to_ascii_lowercase(), v.clone());
            }
            let ancestor_vers = collect_ancestor_map(&inherited_versions, &eco_low, eff_rel_dir);

            let target_framework = merged_props
                .get("targetframework")
                .or_else(|| merged_props.get("targetframeworks"))
                .cloned();
            let package_version = merged_props.get("version").cloned();
            let arch_subsys = merged_props.get("architectural_subsystem").cloned();
            let eff_project_type = if eco_low == "js"
                && !eff_is_aggregator
                && (js_ts_dirs.contains(&eff_dir_low) || has_tsconfig_path_prop(&merged_props))
            {
                "typescript".to_owned()
            } else {
                decl.project_type.clone()
            };
            let eff_language = if eco_low == "js" && eff_project_type == "typescript" {
                "typescript".to_owned()
            } else {
                decl.ecosystem.clone()
            };

            // If a sibling JS worker manifest (`wrangler.toml`) sits in the same directory as an
            // existing JS `package.json`, merge its specialized role & project_type onto that JS project
            // (never clobbering a co-located Rust/Go/Python project in the same folder).
            if !eff_is_aggregator
                && decl.role != NodeKind::TestSuite
                && eco_low == "js"
                && ce_semantics::typed_bridge::is_worker_project_type(&decl.project_type)
                && let Some(&existing_idx) = proj_by_dir.get(&eff_dir_low)
                && matches!(
                    graph.data(existing_idx),
                    NodeData::Project(ep) if ep.ecosystem.eq_ignore_ascii_case("js")
                )
            {
                if let NodeData::Project(ep) = graph.data_mut(existing_idx) {
                    ep.project_type = decl.project_type.clone();
                    ep.role = NodeKind::Worker.label().to_owned();
                    ep.primary_role = Some(NodeKind::Worker.label().to_owned());
                }
                continue;
            }

            let role_str = eff_role.label().to_owned();
            let node = GraphNode::new(
                pid.clone(),
                effective_name.clone(),
                NodeData::Project(ProjectProps {
                    ecosystem: decl.ecosystem.clone(),
                    project_type: eff_project_type.clone(),
                    language: Some(eff_language),
                    role: role_str.clone(),
                    manifest_path: Some(snap.rel_path.clone()),
                    package_name: decl.package_name.clone(),
                    package_version: package_version.clone(),
                    target_framework: target_framework.clone(),
                    is_test: eff_is_test,
                    is_aggregator: eff_is_aggregator,
                    layer: None,
                    primary_role: Some(role_str.clone()),
                    secondary_roles: Vec::new(),
                    all_roles: vec![role_str],
                    architectural_subsystem: arch_subsys,
                }),
            )
            .with_path(eff_rel_dir.to_owned())
            .with_file_path(snap.rel_path.clone());

            let (proj_node_idx, _) = graph.add_node_or_get(node);
            graph.add_edge(
                projects_struct_idx,
                proj_node_idx,
                RelationshipKind::Contains,
                EdgeData::None,
            );
            // Physical link: Project -[:LOCATED_IN]-> Folder / Workspace.
            let folder_target = if eff_rel_dir.is_empty() {
                ws_idx
            } else {
                graph
                    .get_by_id(&ids::folder_id(eff_rel_dir))
                    .unwrap_or(ws_idx)
            };
            graph.add_edge(
                proj_node_idx,
                folder_target,
                RelationshipKind::LocatedIn,
                EdgeData::None,
            );

            if !snap.rel_path.is_empty() && eff_rel_dir == snap.rel_dir {
                proj_by_manifest.insert(snap.rel_path.to_ascii_lowercase(), proj_node_idx);
            }
            if !decl.is_aggregator {
                proj_by_dir
                    .entry(eff_dir_low.clone())
                    .or_insert(proj_node_idx);
                proj_by_eco_dir
                    .entry((eco_low.clone(), eff_dir_low.clone()))
                    .or_insert(proj_node_idx);
                proj_by_name
                    .entry((eco_low.clone(), effective_name.to_ascii_lowercase()))
                    .or_insert(proj_node_idx);
                proj_by_name
                    .entry((eco_low.clone(), decl.name.to_ascii_lowercase()))
                    .or_insert(proj_node_idx);
                if let Some(pkg) = &decl.package_name {
                    proj_by_name
                        .entry((eco_low.clone(), pkg.to_ascii_lowercase()))
                        .or_insert(proj_node_idx);
                }
                // Canonical v1 Layer 2: every concrete project produces its own internal `Package`
                // (`Project -[:PRODUCES]-> Package` and `Package -[:IMPLEMENTED_BY]-> Project`).
                let produced_name = decl
                    .package_name
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(effective_name.as_str());
                if !produced_name.is_empty() && !decl.is_test {
                    let pkg_id = ids::package_id(&decl.ecosystem, produced_name);
                    let (pkg_idx, _) = graph.add_node_or_get(GraphNode::new(
                        pkg_id,
                        produced_name,
                        NodeData::Package(PackageProps {
                            ecosystem: decl.ecosystem.clone(),
                            version: package_version.clone(),
                            scope: None,
                            is_workspace_inherited: false,
                        }),
                    ));
                    graph.add_edge(proj_node_idx, pkg_idx, RelationshipKind::Produces, EdgeData::None);
                    graph.add_edge(
                        pkg_idx,
                        proj_node_idx,
                        RelationshipKind::ImplementedBy,
                        EdgeData::None,
                    );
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
                if snap.parser_id == "js.wrangler"
                    && let Some(extra_w) = absorbed_wrangler_deps.get(&eff_dir_low)
                {
                    for d in extra_w {
                        push_resolved_dep(d.clone());
                    }
                }
                if let Some(extra_h) =
                    absorbed_hier_deps.remove(&(eco_low.clone(), eff_dir_low.clone()))
                {
                    for d in extra_h {
                        push_resolved_dep(d);
                    }
                }
                if let Some(extra) =
                    sibling_pkg_configs.get(&(eco_low.clone(), eff_dir_low.clone()))
                {
                    for d in extra {
                        push_resolved_dep(d.clone());
                    }
                }
                for dep in &combined_deps {
                    if eff_is_test || !dep.is_dev_or_test {
                        pkg_names.push(dep.name.to_ascii_lowercase());
                    }
                }
                pending_pkgs.push(PendingPackages {
                    proj_idx: proj_node_idx,
                    eco_low: eco_low.clone(),
                    ecosystem: decl.ecosystem.clone(),
                    is_test: eff_is_test,
                    deps: combined_deps,
                    ancestor_vers,
                });
            }

            let mut all_refs = decl.project_refs.clone();
            if !eff_is_aggregator && eco_low == "js" {
                all_refs.extend(extract_tsconfig_path_refs(&merged_props, eff_rel_dir));
            }
            if !eff_is_aggregator
                && let Some(extra_refs) = colocated_ws_refs.remove(&(
                    eco_low.clone(),
                    eff_dir_low.clone(),
                ))
            {
                all_refs.extend(extra_refs);
            }
            if !all_refs.is_empty() {
                pending_links.push(PendingLinks {
                    proj_idx: proj_node_idx,
                    rel_dir: eff_rel_dir.to_owned(),
                    parent_root_dir: snap.rel_dir.clone(),
                    ecosystem: eco_low.clone(),
                    refs: all_refs,
                });
            }
            if !eff_is_aggregator
                && let Some(leaf_refs) =
                    absorbed_hier_refs.remove(&(eco_low.clone(), eff_dir_low.clone()))
            {
                let mut grouped: FxHashMap<String, Vec<ManifestProjectRef>> = FxHashMap::default();
                for (leaf_dir, pref) in leaf_refs {
                    grouped.entry(leaf_dir).or_default().push(pref);
                }
                let mut grouped_vec: Vec<(String, Vec<ManifestProjectRef>)> =
                    grouped.into_iter().collect();
                grouped_vec.sort_by(|a, b| a.0.cmp(&b.0));
                for (leaf_dir, refs) in grouped_vec {
                    pending_links.push(PendingLinks {
                        proj_idx: proj_node_idx,
                        rel_dir: leaf_dir,
                        parent_root_dir: snap.rel_dir.clone(),
                        ecosystem: eco_low.clone(),
                        refs,
                    });
                }
            }

            let mut produced_pkgs: Vec<String> = Vec::new();
            if !eff_is_test
                && !eff_is_aggregator
                && !matches!(eff_role, NodeKind::Service | NodeKind::App | NodeKind::Worker)
            {
                let self_low = effective_name.to_ascii_lowercase();
                if !self_low.is_empty() {
                    produced_pkgs.push(self_low);
                }
                if let Some(ref own_pkg) = decl.package_name {
                    let own_low = own_pkg.to_ascii_lowercase();
                    if !own_low.is_empty() && !produced_pkgs.contains(&own_low) {
                        produced_pkgs.push(own_low);
                    }
                }
            }

            let pid_static = leak_or_match_parser_id(&snap.parser_id);
            if let Some(existing) = resolved_projects.iter_mut().find(|p| p.id == pid) {
                for p in pkg_names {
                    if !existing.packages.contains(&p) {
                        existing.packages.push(p);
                    }
                }
                for p in produced_pkgs {
                    if !existing.produced_packages.contains(&p) {
                        existing.produced_packages.push(p);
                    }
                }
            } else {
                resolved_projects.push(ResolvedProject {
                    id: pid,
                    name: effective_name,
                    rel_dir: eff_rel_dir.to_owned(),
                    manifest_path: snap.rel_path.clone(),
                    ecosystem: decl.ecosystem.clone(),
                    project_type: eff_project_type,
                    role: eff_role,
                    is_test: eff_is_test,
                    is_aggregator: eff_is_aggregator,
                    parser_id: pid_static,
                    package_name: decl.package_name.clone(),
                    package_version,
                    target_framework,
                    packages: pkg_names,
                    produced_packages: produced_pkgs,
                    graph_node: Some(proj_node_idx),
                    syntax_node: None,
                    semantic_node: None,
                });
            }
        }
    }

    // Keep `ResolvedProject.packages` strictly to external dependencies (excluding local workspace
    // projects in `proj_by_name`) so internal sibling references inside a library monorepo
    // (e.g., `@mikro-orm/postgresql` -> `@mikro-orm/core`) do not bypass self-implementation
    // suppression by pretending to be an external third-party dependency.
    for rp in &mut resolved_projects {
        let eco_low = rp.ecosystem.to_ascii_lowercase();
        rp.packages
            .retain(|dep| !proj_by_name.contains_key(&(eco_low.clone(), dep.clone())));
    }

    let MaterializedPackages {
        mut local_dep_edges,
        non_dev_local_deps,
        dev_local_deps,
    } = materialize_pending_packages(pending_pkgs, &proj_by_name, graph);

    // 3. Link local project-to-project references and workspace members.
    for item in pending_links {
        let sln_dir = nearest_workspace_dir(
            workspace_dirs_by_eco.get(&item.ecosystem).map(Vec::as_slice),
            &item.rel_dir,
        );
        let item_dir_low = item.rel_dir.trim_matches('/').to_ascii_lowercase();
        let repo_root = enclosing_git_root(&item_dir_low, &git_repo_dirs_low);
        for pref in item.refs {
            let expanded = expand_project_ref_macros(
                &pref.target_path,
                sln_dir,
                &item.rel_dir,
                &item.parent_root_dir,
                repo_root,
            );
            let joined = if expanded.starts_with('/') {
                expanded.trim_start_matches('/').to_ascii_lowercase()
            } else {
                join_relative_path(&item.rel_dir, &expanded).to_ascii_lowercase()
            };
            let clean_gradle_ref = pref
                .target_path
                .trim_start_matches(':')
                .replace(':', "/")
                .to_ascii_lowercase();
            let gradle_ws_joined = if clean_gradle_ref.is_empty() {
                String::new()
            } else if sln_dir.is_empty() {
                clean_gradle_ref.clone()
            } else {
                format!("{}/{}", sln_dir.to_ascii_lowercase(), clean_gradle_ref)
            };
            let gradle_leaf = clean_gradle_ref
                .rsplit('/')
                .next()
                .unwrap_or(&clean_gradle_ref);
            let target = proj_by_manifest
                .get(&joined)
                .or_else(|| proj_by_eco_dir.get(&(item.ecosystem.clone(), joined.clone())))
                .or_else(|| proj_by_dir.get(&joined))
                .or_else(|| {
                    expanded.starts_with('/').then(|| {
                        resolve_rooted_suffix_dir(
                            &item.ecosystem,
                            &joined,
                            &proj_by_eco_dir,
                            &proj_by_dir,
                        )
                    })?
                })
                .or_else(|| {
                    (!gradle_ws_joined.is_empty())
                        .then(|| proj_by_dir.get(&gradle_ws_joined))
                        .flatten()
                })
                .or_else(|| {
                    proj_by_name.get(&(item.ecosystem.clone(), pref.target_path.to_ascii_lowercase()))
                })
                .or_else(|| {
                    pref.alias.as_deref().and_then(|al| {
                        let al_low = al.to_ascii_lowercase();
                        proj_by_eco_dir
                            .get(&(item.ecosystem.clone(), al_low.clone()))
                            .or_else(|| proj_by_dir.get(&al_low))
                            .or_else(|| proj_by_name.get(&(item.ecosystem.clone(), al_low)))
                    })
                })
                .or_else(|| {
                    (!gradle_leaf.is_empty())
                        .then(|| proj_by_name.get(&(item.ecosystem.clone(), gradle_leaf.to_owned())))
                        .flatten()
                })
                .or_else(|| {
                    resolve_ancestor_proj_dir(&joined, &proj_by_dir)
                        .filter(|&&idx| idx != item.proj_idx)
                })
                .copied();
            if let Some(target_idx) = target
                && target_idx != item.proj_idx
            {
                let is_dev_only = !pref.is_workspace_member
                    && dev_local_deps.contains(&(item.proj_idx, target_idx))
                    && !non_dev_local_deps.contains(&(item.proj_idx, target_idx));
                if is_dev_only {
                    continue;
                }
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

    // 4. Link nested monorepo sub-projects to their nearest same-ecosystem ancestor project
    //    (`ParentProject -[:CONTAINS]-> ChildProject`), matching v1 monorepo visibility (e.g.
    //    Laravel root `composer.json` containing `src/Illuminate/*` sub-packages).
    for child in &resolved_projects {
        let Some(child_idx) = child.graph_node else {
            continue;
        };
        let child_dir = child.rel_dir.trim_matches('/');
        if child_dir.is_empty() {
            continue;
        }
        let best_parent = resolved_projects
            .iter()
            .filter(|p| {
                p.graph_node.is_some_and(|pi| pi != child_idx)
                    && p.ecosystem.eq_ignore_ascii_case(&child.ecosystem)
            })
            .filter_map(|p| {
                let gn = p.graph_node?;
                let pdir = p.rel_dir.trim_matches('/');
                let is_ancestor = pdir.is_empty()
                    || (child_dir.len() > pdir.len()
                        && child_dir.starts_with(pdir)
                        && child_dir.as_bytes().get(pdir.len()) == Some(&b'/'));
                is_ancestor.then_some((pdir.len(), gn, !p.is_aggregator && p.role == NodeKind::App))
            })
            .max_by_key(|(len, _, _)| *len);
        if let Some((_, parent_idx, parent_is_concrete_app)) = best_parent {
            graph.add_edge(parent_idx, child_idx, RelationshipKind::Contains, EdgeData::None);
            if parent_is_concrete_app && child.role == NodeKind::Library {
                graph.add_edge(parent_idx, child_idx, RelationshipKind::DependsOn, EdgeData::None);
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
    if let Some(alias) = low.strip_prefix("libs.") {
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
    }
    let mut resolved = dep.clone();
    if resolved.name.contains("${") {
        resolved.name = expand_maven_props(&resolved.name, props);
    }
    if let Some(ref v) = resolved.version
        && v.contains("${")
    {
        resolved.version = Some(expand_maven_props(v, props));
    }
    vec![resolved]
}

fn expand_maven_props(input: &str, props: &FxHashMap<String, String>) -> String {
    let mut out = input.to_owned();
    for _ in 0..3 {
        let Some(start) = out.find("${") else {
            break;
        };
        let Some(rel_end) = out[start + 2..].find('}') else {
            break;
        };
        let key = out[start + 2..start + 2 + rel_end].trim().to_ascii_lowercase();
        let Some(val) = props.get(&key) else {
            break;
        };
        out.replace_range(start..start + 2 + rel_end + 1, val);
    }
    out
}

fn shares_significant_token(a: &str, b: &str) -> bool {
    let b_low = b.to_ascii_lowercase();
    let min_tok_len = if !b_low.contains('-') { 6 } else { 7 };
    a.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| tok.len() >= min_tok_len && b_low.contains(&tok.to_ascii_lowercase()))
}

fn resolve_ancestor_proj_dir<'a>(
    joined: &str,
    proj_by_dir: &'a FxHashMap<String, NodeIdx>,
) -> Option<&'a NodeIdx> {
    let mut cur = joined;
    while let Some((parent, _)) = cur.rsplit_once('/') {
        if let Some(idx) = proj_by_dir.get(parent) {
            return Some(idx);
        }
        cur = parent;
    }
    None
}

/// Returns `true` if `dir_leaf` contains at least one alphanumeric token (length >= 2)
/// that is not already present in `decl_name` (e.g. `adsterra-sc-nest` vs `integration-service-adsterra-nest`
/// adds `"sc"`, whereas `bundle-priority` adds nothing to `integration-service-bundle-priority`).
fn dir_adds_distinguishing_token(dir_leaf: &str, decl_name: &str) -> bool {
    let decl_tokens: rustc_hash::FxHashSet<String> = decl_name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 2)
        .map(|t| t.to_ascii_lowercase())
        .collect();
    dir_leaf
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 2)
        .any(|t| !decl_tokens.contains(&t.to_ascii_lowercase()))
}

fn find_absorbed_wrangler_parent(
    rel_dir: &str,
    wrangler_dirs: &rustc_hash::FxHashSet<String>,
) -> Option<String> {
    let norm = rel_dir.trim_matches('/').to_ascii_lowercase();
    let parent = norm.strip_suffix("/workers-site").or_else(|| (norm == "workers-site").then_some(""))?;
    wrangler_dirs.contains(parent).then(|| parent.to_owned())
}

fn is_nested_src_manifest(rel_dir_low: &str, concrete_js_dirs: &[String]) -> bool {
    concrete_js_dirs.iter().any(|parent| {
        if parent.is_empty() {
            rel_dir_low.starts_with("src/")
        } else {
            rel_dir_low.starts_with(&format!("{parent}/src/"))
        }
    })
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
        is_dev_or_test: orig.is_dev_or_test,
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

/// Expands workspace/project path macros (`$(SolutionDir)`, `$(MSBuildThisFileDirectory)`,
/// `$(MSBuildProjectDirectory)`, `$(ParentRoot)`, `$(RepoRoot)`) into normalized workspace paths.
fn expand_project_ref_macros(
    raw_ref: &str,
    sln_dir: &str,
    project_dir: &str,
    parent_root_dir: &str,
    repo_root_dir: &str,
) -> String {
    let normalized = raw_ref.replace('\\', "/");
    let low = normalized.to_ascii_lowercase();
    for (macro_tok, base) in [
        ("$(solutiondir)", sln_dir),
        ("$(msbuildthisfiledirectory)", project_dir),
        ("$(msbuildprojectdirectory)", project_dir),
        ("$(parentroot)", parent_root_dir),
        ("$(reporoot)", repo_root_dir),
    ] {
        if let Some(idx) = low.find(macro_tok) {
            let rest = normalized[idx + macro_tok.len()..].trim_start_matches('/');
            let joined = join_relative_path(base, rest);
            return format!("/{joined}");
        }
    }
    normalized
}

fn resolve_rooted_suffix_dir<'a>(
    eco_low: &str,
    joined: &str,
    proj_by_eco_dir: &'a FxHashMap<(String, String), NodeIdx>,
    proj_by_dir: &'a FxHashMap<String, NodeIdx>,
) -> Option<&'a NodeIdx> {
    if joined.is_empty() {
        return None;
    }
    let suffix = format!("/{joined}");
    let mut eco_best: Option<(&str, &NodeIdx)> = None;
    for ((e, d), idx) in proj_by_eco_dir {
        if e == eco_low
            && d.ends_with(&suffix)
            && eco_best.is_none_or(|(bd, _)| d.as_str() < bd)
        {
            eco_best = Some((d.as_str(), idx));
        }
    }
    if let Some((_, idx)) = eco_best {
        return Some(idx);
    }
    let mut any_best: Option<(&str, &NodeIdx)> = None;
    for (d, idx) in proj_by_dir {
        if d.ends_with(&suffix) && any_best.is_none_or(|(bd, _)| d.as_str() < bd) {
            any_best = Some((d.as_str(), idx));
        }
    }
    any_best.map(|(_, idx)| idx)
}

fn is_cf_box_decl(decl: &ParsedManifestData) -> bool {
    decl.ecosystem.eq_ignore_ascii_case("coldfusion")
        && !decl.is_test
        && (decl_has_prop_true(decl, "has_box_json")
            || decl.project_type.eq_ignore_ascii_case("commandbox"))
}

struct WorkspaceMemberScope {
    ecosystem: String,
    ws_dir: String,
    member_patterns: Vec<String>,
}

fn normalize_ws_member_pattern(
    ws_dir_low: &str,
    raw_target: &str,
    manifest_paths: &rustc_hash::FxHashSet<String>,
    dir_paths: &rustc_hash::FxHashSet<String>,
    manifest_exts: &rustc_hash::FxHashSet<String>,
) -> String {
    let slash = raw_target.replace('\\', "/");
    let mut trimmed = slash.trim();
    while let Some(rest) = trimmed.strip_prefix("./") {
        trimmed = rest;
    }
    trimmed = trimmed.trim_start_matches('/').trim_end_matches('/');
    if trimmed.is_empty() || trimmed == "." {
        return String::new();
    }
    let joined_low = join_relative_path(ws_dir_low, trimmed).to_ascii_lowercase();
    if joined_low.is_empty() {
        return String::new();
    }
    let is_known_manifest_file = manifest_paths.contains(&joined_low)
        || (!dir_paths.contains(&joined_low)
            && !joined_low.contains(['*', '?'])
            && joined_low
                .rsplit('/')
                .next()
                .and_then(|f| f.rsplit_once('.'))
                .is_some_and(|(_, ext)| manifest_exts.contains(ext)));
    if is_known_manifest_file {
        joined_low
            .rsplit_once('/')
            .map(|(parent, _)| parent.to_owned())
            .unwrap_or_default()
    } else {
        joined_low
    }
}

fn collect_workspace_member_scopes(snapshots: &[ManifestSnapshot]) -> Vec<WorkspaceMemberScope> {
    let mut manifest_paths: rustc_hash::FxHashSet<String> = rustc_hash::FxHashSet::default();
    let mut dir_paths: rustc_hash::FxHashSet<String> = rustc_hash::FxHashSet::default();
    let mut manifest_exts: rustc_hash::FxHashSet<String> = rustc_hash::FxHashSet::default();
    for snap in snapshots {
        let dir_low = snap.rel_dir.trim_matches('/').to_ascii_lowercase();
        if !dir_low.is_empty() {
            dir_paths.insert(dir_low);
        }
        let path_low = snap.rel_path.trim_matches('/').to_ascii_lowercase();
        if !path_low.is_empty() {
            if let Some((_, ext)) = path_low
                .rsplit('/')
                .next()
                .and_then(|f| f.rsplit_once('.'))
                && !ext.is_empty()
            {
                manifest_exts.insert(ext.to_owned());
            }
            manifest_paths.insert(path_low);
        }
    }

    let mut merged: std::collections::BTreeMap<(String, String), Vec<String>> =
        std::collections::BTreeMap::new();
    for snap in snapshots {
        let ws_dir_low = snap.rel_dir.trim_matches('/').to_ascii_lowercase();
        for decl in &snap.declarations {
            if decl.kind != ManifestKind::Workspace || snap.parser_id == "jvm.gradle" {
                continue;
            }
            let pats: Vec<String> = decl
                .project_refs
                .iter()
                .filter(|r| r.is_workspace_member && !r.target_path.trim().is_empty())
                .map(|r| {
                    normalize_ws_member_pattern(
                        &ws_dir_low,
                        &r.target_path,
                        &manifest_paths,
                        &dir_paths,
                        &manifest_exts,
                    )
                })
                .filter(|p| !p.is_empty())
                .collect();
            if pats.is_empty() {
                continue;
            }
            let eco_low = decl.ecosystem.to_ascii_lowercase();
            let any_match = snapshots.iter().any(|s| {
                s.declarations.iter().any(|d| {
                    if d.kind != ManifestKind::Project || !d.ecosystem.eq_ignore_ascii_case(&eco_low) {
                        return false;
                    }
                    let sdir = decl_rel_dir(d, &s.rel_dir).trim_matches('/').to_ascii_lowercase();
                    sdir != ws_dir_low && pats.iter().any(|pat| workspace_member_glob_matches(pat, &sdir))
                })
            });
            if any_match {
                let entry = merged.entry((eco_low, ws_dir_low.clone())).or_default();
                for p in pats {
                    if !entry.contains(&p) {
                        entry.push(p);
                    }
                }
            }
        }
    }
    merged
        .into_iter()
        .map(|((ecosystem, ws_dir), member_patterns)| WorkspaceMemberScope {
            ecosystem,
            ws_dir,
            member_patterns,
        })
        .collect()
}

fn is_published_vscode_ext(decl: &ParsedManifestData) -> bool {
    decl.properties.iter().any(|(k, _)| {
        k.eq_ignore_ascii_case("publisher") || k.eq_ignore_ascii_case("is_vscode_extension")
    })
}

#[allow(clippy::too_many_arguments)]
fn refine_js_project_display_name(
    decl: &ParsedManifestData,
    rel_dir: &str,
    parser_id: &str,
    snap_dir_low: &str,
    ws_name: &str,
    raw_effective_name: &str,
    eff_is_test: bool,
    dir_leaf_counts: &FxHashMap<String, usize>,
    decl_name_counts: &FxHashMap<String, usize>,
    concrete_js_dirs: &[String],
) -> String {
    let is_published_extension_or_pkg = is_published_vscode_ext(decl);
    if !(decl.ecosystem.eq_ignore_ascii_case("js")
        && !decl.is_aggregator
        && !eff_is_test
        && decl.role != NodeKind::Library
        && !is_published_extension_or_pkg
        && parser_id != "js.nx"
        && parser_id != "js.wrangler")
    {
        return raw_effective_name.to_owned();
    }
    if !rel_dir.is_empty() {
        let dir_leaf = rel_dir.trim_matches('/').rsplit('/').next().unwrap_or("");
        let dir_low = dir_leaf.to_ascii_lowercase();
        let decl_low = decl.name.to_ascii_lowercase();
        let unique_folder = dir_leaf_counts.get(&dir_low).copied().unwrap_or(0) == 1;
        let name_free =
            dir_low == decl_low || decl_name_counts.get(&dir_low).copied().unwrap_or(0) == 0;
        let is_child_wrapper = !decl.dependencies.is_empty()
            && decl
                .dependencies
                .iter()
                .all(|d| d.scope.as_deref().is_some_and(|s| s.eq_ignore_ascii_case("dev")))
            && concrete_js_dirs
                .iter()
                .any(|d| d.starts_with(&format!("{snap_dir_low}/")));
        let dir_refines_name = shares_significant_token(dir_leaf, &decl.name)
            && dir_adds_distinguishing_token(dir_leaf, &decl.name);
        if !dir_leaf.is_empty()
            && !ce_semantics::typed_bridge::is_generic_project_folder(dir_leaf)
            && unique_folder
            && name_free
            && (dir_refines_name || is_child_wrapper)
        {
            dir_leaf.to_owned()
        } else {
            raw_effective_name.to_owned()
        }
    } else if !ws_name.is_empty() && shares_significant_token(ws_name, &decl.name) {
        ws_name.to_owned()
    } else {
        raw_effective_name.to_owned()
    }
}

fn has_tsconfig_path_prop(merged_props: &FxHashMap<String, String>) -> bool {
    merged_props.keys().any(|k| k.starts_with("path:"))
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

fn workspace_member_glob_matches(pattern: &str, dir_path: &str) -> bool {
    let pat_segs: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let dir_segs: Vec<&str> = dir_path.split('/').filter(|s| !s.is_empty()).collect();
    fn rec(p: &[&str], d: &[&str]) -> bool {
        match (p.first(), d.first()) {
            (None, None) => true,
            (Some(&"**"), _) => {
                rec(&p[1..], d) || (!d.is_empty() && rec(p, &d[1..]))
            }
            (Some(&ps), Some(&ds)) => {
                let seg_ok = if ps == "*" {
                    true
                } else if let Some(prefix) = ps.strip_suffix('*') {
                    ds.starts_with(prefix)
                } else if let Some(suffix) = ps.strip_prefix('*') {
                    ds.ends_with(suffix)
                } else {
                    ps == ds
                };
                seg_ok && rec(&p[1..], &d[1..])
            }
            _ => false,
        }
    }
    rec(&pat_segs, &dir_segs)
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

fn is_test_or_sample_project_name(name: &str) -> bool {
    let low = name.trim().to_ascii_lowercase();
    if low.is_empty() {
        return false;
    }
    const EXACT: &[&str] = &[
        "benchmark",
        "benchmarks",
        "examples",
        "samples",
        "demos",
        "playground",
        "playgrounds",
        "baselineprofile",
        "api_tests",
        "api-tests",
        "api-tester",
    ];
    if EXACT.contains(&low.as_str()) {
        return true;
    }
    const PREFIXES: &[&str] = &[
        "sample.",
        "sample-",
        "example.",
        "example-",
        "benchmark.",
        "benchmark-",
        "mock.",
        "mock-",
    ];
    if PREFIXES.iter().any(|p| low.starts_with(p)) {
        return true;
    }
    const SUFFIXES: &[&str] = &[
        ".tests",
        ".test",
        "-tests",
        "-test",
        "_tests",
        "_test",
        "-testsuite",
        ".testsuite",
        ".benchmarks",
        "-benchmarks",
        ".benchmark",
        "-benchmark",
        ".mock",
        "-mock",
        "-example",
        "-examples",
        "-sample",
        "-samples",
        ".unittests",
        ".integrationtests",
    ];
    SUFFIXES.iter().any(|s| low.ends_with(s))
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

#[cfg(test)]
mod tests {
    use super::*;
    use ce_ontology::{NodeData, NodeKind};

    fn test_graph() -> (WorkGraph, NodeIdx, NodeIdx) {
        let mut g = WorkGraph::new();
        let (ws_idx, _) = g.add_node_or_get(GraphNode::new(
            ids::WORKSPACE_ID,
            "root",
            NodeData::Workspace(ce_ontology::WorkspaceProps::default()),
        ));
        let (ps_idx, _) = g.add_node_or_get(GraphNode::new(
            ids::PROJECTS_STRUCT_ID,
            "Projects",
            NodeData::ProjectsStructure,
        ));
        (g, ps_idx, ws_idx)
    }

    fn decl(name: &str, eco: &str, ptype: &str) -> ParsedManifestData {
        ParsedManifestData {
            kind: ManifestKind::Project,
            name: name.to_owned(),
            package_name: None,
            ecosystem: eco.to_owned(),
            project_type: ptype.to_owned(),
            role: NodeKind::Project,
            is_test: false,
            is_aggregator: false,
            extends: None,
            dependencies: Vec::new(),
            project_refs: Vec::new(),
            properties: Vec::new(),
            excluded_paths: Vec::new(),
        }
    }

    fn snap(parser_id: &str, rel_path: &str, rel_dir: &str, decls: Vec<ParsedManifestData>) -> ManifestSnapshot {
        ManifestSnapshot {
            parser_id: parser_id.to_owned(),
            rel_path: rel_path.to_owned(),
            rel_dir: rel_dir.to_owned(),
            content_hash: String::new(),
            declarations: decls,
        }
    }

    #[test]
    fn aggregator_skip_and_ws_scopes_normalization_for_slnx_csproj_and_cargo_dot_slash() {
        let (mut g, ps_idx, ws_idx) = test_graph();

        let mut cargo_ws = decl("rust-ws", "rust", "cargo");
        cargo_ws.kind = ManifestKind::Workspace;
        cargo_ws.is_aggregator = true;
        cargo_ws.project_refs.push(ManifestProjectRef {
            target_path: "./crates/core/".to_owned(),
            alias: None,
            is_workspace_member: true,
        });

        let cargo_core = decl("core", "rust", "cargo");
        let cargo_fixture = decl("fixture-crate", "rust", "cargo");

        let mut slnx = decl("AppSln", "dotnet", "solution");
        slnx.kind = ManifestKind::Workspace;
        slnx.is_aggregator = true;
        slnx.project_refs.push(ManifestProjectRef {
            target_path: "src/Api/Api.csproj".to_owned(),
            alias: None,
            is_workspace_member: true,
        });

        let cs_api = decl("Api", "dotnet", "web");
        let cs_unlisted = decl("UnlistedSample", "dotnet", "library");

        let mut pnpm_ws = decl("pnpm-ws", "js", "pnpm");
        pnpm_ws.kind = ManifestKind::Workspace;
        pnpm_ws.is_aggregator = true;
        pnpm_ws.project_refs.push(ManifestProjectRef {
            target_path: "packages/*".to_owned(),
            alias: None,
            is_workspace_member: true,
        });
        let js_pkg = decl("ui", "js", "npm");

        let snaps = vec![
            snap("rust.cargo", "Cargo.toml", "", vec![cargo_ws]),
            snap("rust.cargo", "crates/core/Cargo.toml", "crates/core", vec![cargo_core]),
            snap("rust.cargo", "examples/fix/Cargo.toml", "examples/fix", vec![cargo_fixture]),
            snap("dotnet.sln", "App.slnx", "", vec![slnx]),
            snap("dotnet.csproj", "src/Api/Api.csproj", "src/Api", vec![cs_api]),
            snap("dotnet.csproj", "samples/UnlistedSample/UnlistedSample.csproj", "samples/UnlistedSample", vec![cs_unlisted]),
            snap("js.npm", "pnpm-workspace.yaml", "", vec![pnpm_ws]),
            snap("js.npm", "packages/ui/package.json", "packages/ui", vec![js_pkg]),
        ];

        let (ownership, _) = resolve_projects_into_graph(&snaps, &mut g, ps_idx, ws_idx);
        let names: Vec<&str> = ownership.projects().iter().map(|p| p.name.as_str()).collect();
        assert!(names.contains(&"core"), "Cargo ./ member must resolve: {names:?}");
        assert!(names.contains(&"Api"), ".slnx .csproj member must normalize to parent dir: {names:?}");
        assert!(names.contains(&"ui"), "pnpm workspace member must resolve: {names:?}");
        assert!(!names.contains(&"rust-ws"), "virtual Cargo workspace must not emit Project");
        assert!(!names.contains(&"AppSln"), ".slnx aggregator must not emit Project");
        assert!(!names.contains(&"pnpm-ws"), "pnpm-workspace aggregator must not emit Project");
        assert!(!names.contains(&"fixture-crate"), "non-member Cargo crate must be excluded");
        assert!(!names.contains(&"UnlistedSample"), "non-member csproj must be excluded");
    }

    #[test]
    fn coldfusion_absorbs_nested_application_cfc_and_sbt_subprojects_resolve_separate_dirs() {
        let (mut g, ps_idx, ws_idx) = test_graph();

        let mut cf_root = decl("my-cf-app", "coldfusion", "coldfusion");
        cf_root.properties.push(("has_box_json".to_owned(), "true".to_owned()));
        let mut cf_nested = decl("nested", "coldfusion", "coldfusion");
        cf_nested.properties.push(("cf_minimal_app".to_owned(), "true".to_owned()));

        let mut sbt_root = decl("scala-mono", "jvm", "sbt");
        sbt_root.is_aggregator = true;
        let mut sbt_sub = decl("acme-core", "jvm", "sbt");
        sbt_sub
            .properties
            .push(("project_dir".to_owned(), "scala-mono/modules/core".to_owned()));

        let snaps = vec![
            snap("cf.box", "cf/box.json", "cf", vec![cf_root]),
            snap("cf.box", "cf/sub/Application.cfc", "cf/sub", vec![cf_nested]),
            snap(
                "jvm.sbt",
                "scala-mono/build.sbt",
                "scala-mono",
                vec![sbt_root, sbt_sub],
            ),
        ];

        let (ownership, _) = resolve_projects_into_graph(&snaps, &mut g, ps_idx, ws_idx);
        let projs: Vec<(&str, &str)> = ownership
            .projects()
            .iter()
            .map(|p| (p.name.as_str(), p.rel_dir.as_str()))
            .collect();
        assert!(projs.contains(&("my-cf-app", "cf")), "root CF app kept: {projs:?}");
        assert!(!projs.iter().any(|(n, _)| *n == "nested"), "nested CF app absorbed: {projs:?}");
        assert!(
            projs.contains(&("acme-core", "scala-mono/modules/core")),
            "sbt child subproject resolved with project_dir: {projs:?}"
        );
        assert!(!projs.iter().any(|(n, _)| *n == "scala-mono"), "aggregator sbt root skipped: {projs:?}");
    }

    #[test]
    fn root_package_json_workspace_aggregator_is_skipped_while_non_root_extension_ws_stays() {
        let (mut g, ps_idx, ws_idx) = test_graph();

        let root_pkg = decl("mono-root", "js", "javascript");
        let mut root_ws = decl("mono-root", "js", "npm");
        root_ws.kind = ManifestKind::Workspace;
        root_ws.is_aggregator = true;
        root_ws.project_refs.push(ManifestProjectRef {
            target_path: "packages/*".to_owned(),
            alias: None,
            is_workspace_member: true,
        });

        let pkg_a = decl("pkg-a", "js", "npm");
        let sub_ext = decl("my-vscode-ext", "js", "javascript");
        let mut sub_ext_ws = decl("my-vscode-ext", "js", "npm");
        sub_ext_ws.kind = ManifestKind::Workspace;
        sub_ext_ws.is_aggregator = true;
        sub_ext_ws.project_refs.push(ManifestProjectRef {
            target_path: "webview".to_owned(),
            alias: None,
            is_workspace_member: true,
        });
        let webview = decl("my-webview", "js", "npm");

        let snaps = vec![
            snap("js.package_json", "package.json", "", vec![root_pkg, root_ws]),
            snap("js.package_json", "packages/pkg-a/package.json", "packages/pkg-a", vec![pkg_a]),
            snap(
                "js.package_json",
                "packages/vscode-extension/package.json",
                "packages/vscode-extension",
                vec![sub_ext, sub_ext_ws],
            ),
            snap(
                "js.package_json",
                "packages/vscode-extension/webview/package.json",
                "packages/vscode-extension/webview",
                vec![webview],
            ),
        ];

        let (ownership, _) = resolve_projects_into_graph(&snaps, &mut g, ps_idx, ws_idx);
        let names: Vec<&str> = ownership.projects().iter().map(|p| p.name.as_str()).collect();
        assert!(!names.contains(&"mono-root"), "root package.json workspace aggregator must not emit Project: {names:?}");
        assert!(names.contains(&"pkg-a"), "member package must remain: {names:?}");
        assert!(names.contains(&"my-vscode-ext"), "non-root nested workspace package must remain: {names:?}");
        assert!(names.contains(&"my-webview"), "nested webview member must remain: {names:?}");
    }
}
