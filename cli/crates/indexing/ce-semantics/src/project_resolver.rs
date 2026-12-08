//! Universal Layer 2 cross-manifest UAST project & inheritance resolver (`docs/architecture/parser-architecture.md`).
//!
//! Consumes pure manifest `(rel_path, source, UastArena, NodeId)` documents produced by
//! `ProjectParser`s (zero `std::fs`) and resolves:
//! 1. Central property sheets (`Directory.Build.props`, `Directory.Packages.props`, `tsconfig.json`),
//!    merging inherited package versions and build properties into child projects in nearest-ancestor order.
//! 2. Workspace / solution aggregators (`.sln`, `.slnx`, `go.work`, `pnpm-workspace.yaml`).
//! 3. Deepest-match file ownership (`find_deepest_owner`).

use ce_uast::{DependencyScope, NodeId, NodePayload, ProjectRoleHint, PropertySheetKind, UastArena};
use rustc_hash::FxHashMap;

/// Input manifest UAST produced by a [`ce_parser_sdk::ProjectParser`].
pub struct ManifestInput<'a> {
    pub rel_path: &'a str,
    pub source: &'a str,
    pub arena: &'a UastArena,
    pub root: NodeId,
}

/// Resolved external or workspace-inherited package dependency.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDependency {
    pub name: String,
    pub version: Option<String>,
    pub scope: DependencyScope,
    pub is_workspace_inherited: bool,
}

/// Resolved project (Layer 2) with inherited build properties and central package versions applied.
#[derive(Debug, Clone)]
pub struct ResolvedProject {
    pub name: String,
    pub package_name: String,
    pub ecosystem: String,
    pub project_type: String,
    pub manifest_path: String,
    pub rel_dir: String,
    pub role_hint: ProjectRoleHint,
    pub is_test: bool,
    pub dependencies: Vec<ResolvedDependency>,
    pub project_refs: Vec<String>,
    pub properties: FxHashMap<String, String>,
}

/// Resolved workspace / solution aggregator (e.g. `.sln`, `.slnx`).
#[derive(Debug, Clone)]
pub struct ResolvedWorkspace {
    pub name: String,
    pub ecosystem: String,
    pub manifest_path: String,
    pub rel_dir: String,
    pub member_paths: Vec<String>,
}

/// Result of resolving all discovered manifest UASTs across a workspace.
#[derive(Debug, Default)]
pub struct ResolvedManifestGraph {
    pub workspaces: Vec<ResolvedWorkspace>,
    pub projects: Vec<ResolvedProject>,
}

struct ParsedPropertySheet {
    ecosystem: String,
    rel_dir: String,
    kind: PropertySheetKind,
    package_versions: FxHashMap<String, String>,
    properties: FxHashMap<String, String>,
}

/// Resolves all manifest UASTs into concrete [`ResolvedProject`]s and [`ResolvedWorkspace`]s,
/// applying nearest-ancestor cross-manifest property & package-version inheritance.
pub fn resolve_projects_from_uast(manifests: &[ManifestInput<'_>]) -> ResolvedManifestGraph {
    let mut sheets: Vec<ParsedPropertySheet> = Vec::new();
    let mut workspaces: Vec<ResolvedWorkspace> = Vec::new();
    let mut projects: Vec<ResolvedProject> = Vec::new();

    for m in manifests {
        let rel_dir = parent_dir(m.rel_path);
        m.arena.walk_preorder_pruning(m.root, |id| {
            let Some(node) = m.arena.get(id) else {
                return false;
            };
            match &node.payload {
                NodePayload::PropertySheetDeclaration {
                    ecosystem,
                    kind,
                    dependencies,
                    properties,
                    ..
                } => {
                    let mut pkg_versions = FxHashMap::default();
                    for &did in m.arena.children_of(*dependencies) {
                        if let Some(dn) = m.arena.get(did)
                            && let NodePayload::PackageDependency { name, version, .. } = &dn.payload
                        {
                            let n = m.arena.slice_trimmed(*name, m.source);
                            let v = m.arena.slice_trimmed(*version, m.source);
                            if !n.is_empty() && !v.is_empty() {
                                pkg_versions.insert(n.to_ascii_lowercase(), v.to_owned());
                            }
                        }
                    }
                    let mut prop_map = FxHashMap::default();
                    for &pid in m.arena.children_of(*properties) {
                        if let Some(pn) = m.arena.get(pid)
                            && let NodePayload::BuildProperty { key, value } = &pn.payload
                        {
                            let k = m.arena.slice_trimmed(*key, m.source);
                            let v = m.arena.slice_trimmed(*value, m.source);
                            if !k.is_empty() {
                                prop_map.insert(k.to_owned(), v.to_owned());
                            }
                        }
                    }
                    sheets.push(ParsedPropertySheet {
                        ecosystem: m.arena.slice_trimmed(*ecosystem, m.source).to_owned(),
                        rel_dir: rel_dir.clone(),
                        kind: *kind,
                        package_versions: pkg_versions,
                        properties: prop_map,
                    });
                    false
                }
                NodePayload::WorkspaceDeclaration {
                    name,
                    ecosystem,
                    members,
                    ..
                } => {
                    let mut member_paths = Vec::new();
                    for &mid in m.arena.children_of(*members) {
                        if let Some(mn) = m.arena.get(mid)
                            && let NodePayload::ProjectReference { target_path, .. } = &mn.payload
                        {
                            let p = m.arena.slice_trimmed(*target_path, m.source);
                            if !p.is_empty() {
                                member_paths.push(normalize_rel_path(&rel_dir, p));
                            }
                        }
                    }
                    workspaces.push(ResolvedWorkspace {
                        name: m.arena.slice_trimmed(*name, m.source).to_owned(),
                        ecosystem: m.arena.slice_trimmed(*ecosystem, m.source).to_owned(),
                        manifest_path: normalize_slashes(m.rel_path),
                        rel_dir: rel_dir.clone(),
                        member_paths,
                    });
                    false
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
                    ..
                } => {
                    let mut deps_vec = Vec::new();
                    for &did in m.arena.children_of(*dependencies) {
                        if let Some(dn) = m.arena.get(did)
                            && let NodePayload::PackageDependency {
                                name: dn_name,
                                version,
                                scope,
                                is_workspace_inherited,
                            } = &dn.payload
                        {
                            let n = m.arena.slice_trimmed(*dn_name, m.source);
                            let v = m.arena.slice_trimmed(*version, m.source);
                            if !n.is_empty() {
                                deps_vec.push(ResolvedDependency {
                                    name: n.to_owned(),
                                    version: (!v.is_empty()).then(|| v.to_owned()),
                                    scope: *scope,
                                    is_workspace_inherited: *is_workspace_inherited,
                                });
                            }
                        }
                    }
                    let mut refs_vec = Vec::new();
                    for &rid in m.arena.children_of(*project_refs) {
                        if let Some(rn) = m.arena.get(rid)
                            && let NodePayload::ProjectReference { target_path, .. } = &rn.payload
                        {
                            let p = m.arena.slice_trimmed(*target_path, m.source);
                            if !p.is_empty() {
                                refs_vec.push(normalize_rel_path(&rel_dir, p));
                            }
                        }
                    }
                    let mut prop_map = FxHashMap::default();
                    for &pid in m.arena.children_of(*properties) {
                        if let Some(pn) = m.arena.get(pid)
                            && let NodePayload::BuildProperty { key, value } = &pn.payload
                        {
                            let k = m.arena.slice_trimmed(*key, m.source);
                            let v = m.arena.slice_trimmed(*value, m.source);
                            if !k.is_empty() {
                                prop_map.insert(k.to_owned(), v.to_owned());
                            }
                        }
                    }
                    projects.push(ResolvedProject {
                        name: m.arena.slice_trimmed(*name, m.source).to_owned(),
                        package_name: m.arena.slice_trimmed(*package_name, m.source).to_owned(),
                        ecosystem: m.arena.slice_trimmed(*ecosystem, m.source).to_owned(),
                        project_type: m.arena.slice_trimmed(*project_type, m.source).to_owned(),
                        manifest_path: normalize_slashes(m.rel_path),
                        rel_dir: rel_dir.clone(),
                        role_hint: *role_hint,
                        is_test: *is_test,
                        dependencies: deps_vec,
                        project_refs: refs_vec,
                        properties: prop_map,
                    });
                    false
                }
                _ => true,
            }
        });
    }

    // Apply ancestor property sheets in root -> deepest order (nearest ancestor wins on override,
    // explicit project properties/versions always win over inherited sheet values).
    sheets.sort_by_key(|s| s.rel_dir.len());
    for proj in &mut projects {
        for sheet in &sheets {
            if sheet.ecosystem != proj.ecosystem || !is_ancestor_dir(&sheet.rel_dir, &proj.rel_dir) {
                continue;
            }
            for (k, v) in &sheet.properties {
                proj.properties
                    .entry(k.clone())
                    .or_insert_with(|| v.clone());
            }
            if matches!(
                sheet.kind,
                PropertySheetKind::PackageVersions | PropertySheetKind::BuildProps
            ) {
                for dep in &mut proj.dependencies {
                    if dep.version.is_none()
                        && let Some(ver) = sheet.package_versions.get(&dep.name.to_ascii_lowercase())
                    {
                        dep.version = Some(ver.clone());
                        dep.is_workspace_inherited = true;
                    }
                }
            }
        }
    }

    ResolvedManifestGraph {
        workspaces,
        projects,
    }
}

/// Deepest-match ownership (§3.5 of `docs/architecture/parser-architecture.md`):
/// returns the index of the deepest non-aggregator project whose `rel_dir` contains `file_path`.
pub fn find_deepest_owner(projects: &[ResolvedProject], file_path: &str) -> Option<usize> {
    let file_dir = parent_dir(file_path);
    let mut best: Option<(usize, usize)> = None;
    for (idx, p) in projects.iter().enumerate() {
        if is_ancestor_dir(&p.rel_dir, &file_dir) {
            let depth = if p.rel_dir.is_empty() {
                0
            } else {
                p.rel_dir.len() + 1
            };
            if best.is_none_or(|(_, best_depth)| depth > best_depth) {
                best = Some((idx, depth));
            }
        }
    }
    best.map(|(i, _)| i)
}

fn normalize_slashes(p: &str) -> String {
    p.replace('\\', "/").trim_start_matches("./").to_owned()
}

fn parent_dir(rel_path: &str) -> String {
    let norm = normalize_slashes(rel_path);
    match norm.rsplit_once('/') {
        Some((dir, _)) => dir.to_owned(),
        None => String::new(),
    }
}

fn is_ancestor_dir(ancestor: &str, child: &str) -> bool {
    if ancestor.is_empty() {
        return true;
    }
    if child == ancestor {
        return true;
    }
    child.len() > ancestor.len()
        && child.starts_with(ancestor)
        && child.as_bytes()[ancestor.len()] == b'/'
}

fn normalize_rel_path(base_dir: &str, target: &str) -> String {
    let mut parts: Vec<&str> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir.split('/').filter(|s| !s.is_empty()).collect()
    };
    let clean = target.replace('\\', "/");
    for seg in clean.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}
