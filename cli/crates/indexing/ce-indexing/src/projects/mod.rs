pub(crate) mod cloudflare;
mod deps;
use deps::*;
mod heuristics;
mod js_classify;
mod manifests;
mod polyglot_manifests;
#[cfg(test)]
mod tests;

pub use js_classify::classify_js_project;
pub(crate) use manifests::{
    infer_broker_from_package_id, infer_db_engine_from_package_id,
    is_default_sql_schema_placeholder, is_orm_placeholder_db_name,
};
use heuristics::*;
use js_classify::*;
use manifests::*;
use polyglot_manifests::*;

use std::path::Path;

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::ids;
use ce_parsers_shared::{ExtractedEdge, ExtractedNode};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::options::{is_default_ignored_dir, NON_PROJECT_DIRS};

/// Returns `true` if any directory segment of `rel_path` is an excluded non-project directory.
pub fn is_excluded_manifest_path(rel_path: &str) -> bool {
    let dir = parent_dir(rel_path);
    if dir.is_empty() {
        return false;
    }
    for seg in dir.split('/') {
        let lower = seg.to_ascii_lowercase();
        if is_default_ignored_dir(&lower) || NON_PROJECT_DIRS.contains(&lower.as_str()) {
            return true;
        }
    }
    false
}

/// A discovered build project / package manifest within the workspace.
#[derive(Debug, Clone)]
pub struct DiscoveredProject {
    pub id: String,
    pub workload_id: String,
    pub name: String,
    pub package_name: Option<String>,
    pub rel_dir: String,
    pub manifest_path: String,
    pub project_type: String,
    pub language: String,
    pub role: NodeKind,
}

/// Output of the manifest/project discovery pass.
#[derive(Debug, Default)]
pub struct ProjectDiscoveryResult {
    pub projects: Vec<DiscoveredProject>,
    pub nodes: Vec<ExtractedNode>,
    pub edges: Vec<ExtractedEdge>,
    pub warnings: Vec<String>,
    pub packages_by_project: FxHashMap<String, Vec<String>>,
}

/// Fast directory-prefix index mapping any relative file path to its nearest enclosing project.
pub struct ProjectIndex {
    /// Projects keyed by normalized relative directory (`""` for workspace root).
    by_dir: FxHashMap<String, usize>,
    projects: Vec<DiscoveredProject>,
    packages_by_project: FxHashMap<String, Vec<String>>,
}

impl ProjectIndex {
    pub fn new(projects: Vec<DiscoveredProject>) -> Self {
        Self::with_packages(projects, FxHashMap::default())
    }

    pub fn with_packages(
        projects: Vec<DiscoveredProject>,
        packages_by_project: FxHashMap<String, Vec<String>>,
    ) -> Self {
        let mut by_dir = FxHashMap::with_capacity_and_hasher(projects.len(), Default::default());
        for (i, p) in projects.iter().enumerate() {
            // Keep first discovered manifest per directory (prefer primary build manifest).
            by_dir.entry(p.rel_dir.clone()).or_insert(i);
        }
        Self {
            by_dir,
            projects,
            packages_by_project,
        }
    }

    #[inline]
    pub fn packages_for(&self, project_id: &str) -> &[String] {
        self.packages_by_project
            .get(project_id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Finds the nearest enclosing `DiscoveredProject` for a normalized relative file path.
    pub fn find_owner(&self, rel_file_path: &str) -> Option<&DiscoveredProject> {
        let mut dir = parent_dir(rel_file_path);
        loop {
            if let Some(&idx) = self.by_dir.get(dir) {
                return Some(&self.projects[idx]);
            }
            if dir.is_empty() {
                return None;
            }
            dir = parent_dir(dir);
        }
    }

    #[inline]
    pub fn projects(&self) -> &[DiscoveredProject] {
        &self.projects
    }

    /// Returns `true` if any discovered project matches `worker_name` (by `package_name`, `name`,
    /// normalized service name, or normalized alphanumeric stem, case-insensitive).
    pub fn has_worker_name(&self, worker_name: &str) -> bool {
        let norm_ts = normalize_ts_manifest_name(worker_name);
        let norm_alpha: String = norm_ts
            .as_deref()
            .unwrap_or(worker_name)
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        self.projects.iter().any(|p| {
            p.package_name
                .as_deref()
                .is_some_and(|pn| pn.eq_ignore_ascii_case(worker_name))
                || p.name.eq_ignore_ascii_case(worker_name)
                || norm_ts
                    .as_deref()
                    .is_some_and(|nt| p.name.eq_ignore_ascii_case(nt))
                || {
                    let p_alpha: String = p
                        .name
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric())
                        .map(|c| c.to_ascii_lowercase())
                        .collect();
                    !norm_alpha.is_empty()
                        && (p_alpha == norm_alpha
                            || (norm_alpha.len() >= 8 && norm_alpha.ends_with(&p_alpha) && p_alpha.len() >= 8)
                            || (p_alpha.starts_with("cf") && norm_alpha.ends_with(&p_alpha[2..]) && p_alpha.len() >= 8))
                }
        })
    }
}

#[derive(Debug, Clone)]
pub(super) struct PendingProjectDep {
    pub from_id: String,
    pub target: String,
    pub reason: &'static str,
    pub source_dep: String,
}

/// Discovers projects, packages, and inter-project dependencies from build manifests.
pub fn discover_projects(
    workspace_root: &Path,
    discovered_files: &[String],
) -> ProjectDiscoveryResult {
    let mut result = ProjectDiscoveryResult::default();
    let mut seen_project_ids: FxHashSet<String> = FxHashSet::default();
    let mut seen_workload_ids: FxHashSet<String> = FxHashSet::default();
    let mut seen_packages: FxHashSet<String> = FxHashSet::default();
    let mut pending_project_deps: Vec<PendingProjectDep> = Vec::new();
    let mut produced_pkg_names: Vec<(String, String)> = Vec::new(); // (raw_pkg_name_lower, proj_id)

    // Pre-scan `.slnx` / `.sln` solution files so `.csproj` discovery respects solution membership.
    let (solution_roots, solution_csprojs) = collect_solution_projects(workspace_root, discovered_files);

    // Pre-scan directory metadata in a single pass over discovered files.
    let mut wrangler_manifests: FxHashMap<&str, &str> = FxHashMap::default();
    let mut ng_package_dirs: FxHashSet<&str> = FxHashSet::default();
    let mut index_html_dirs: FxHashSet<&str> = FxHashSet::default();
    let mut package_json_dirs: FxHashSet<&str> = FxHashSet::default();
    let mut nx_project_manifests: FxHashMap<&str, &str> = FxHashMap::default();
    let mut tf_manifests: FxHashMap<&str, &str> = FxHashMap::default();
    let mut dir_files: FxHashMap<&str, Vec<&str>> = FxHashMap::default();

    for rel_path in discovered_files {
        let dir = parent_dir(rel_path);
        dir_files.entry(dir).or_default().push(rel_path.as_str());

        if is_excluded_manifest_path(rel_path) {
            continue;
        }
        let fname = rel_path.rsplit('/').next().unwrap_or(rel_path);
        let lower = fname.to_ascii_lowercase();
        if lower == "wrangler.toml" || lower == "wrangler.jsonc" || lower == "wrangler.json" {
            // Prefer wrangler.toml if multiple exist
            wrangler_manifests
                .entry(dir)
                .and_modify(|existing| {
                    if lower == "wrangler.toml" {
                        *existing = rel_path.as_str();
                    }
                })
                .or_insert(rel_path.as_str());
        } else if lower == "ng-package.json" {
            ng_package_dirs.insert(dir);
        } else if lower == "index.html" {
            index_html_dirs.insert(dir);
            let dir_base = dir_basename(dir);
            if dir_base.eq_ignore_ascii_case("src") || dir_base.eq_ignore_ascii_case("public") {
                index_html_dirs.insert(parent_dir(dir));
            }
        } else if lower == "package.json" {
            package_json_dirs.insert(dir);
        } else if lower == "project.json" {
            nx_project_manifests.insert(dir, rel_path.as_str());
        } else if lower.ends_with(".tf") || lower.ends_with(".tofu") || lower == "terragrunt.hcl" {
            tf_manifests.entry(dir).or_insert(rel_path.as_str());
        }
    }

    let wrangler_dirs: FxHashSet<&str> = wrangler_manifests.keys().copied().collect();

    // Pre-compute which directories have nested wrangler manifests under `<dir>/workers/...`
    // (C# `DetectBuildOrchestratorPropertiesFromBundle`).
    let mut dirs_with_nested_workers: FxHashSet<String> = FxHashSet::default();
    for &w_dir in &wrangler_dirs {
        let mut cur = w_dir;
        while !cur.is_empty() {
            let p = parent_dir(cur);
            if dir_basename(cur).eq_ignore_ascii_case("workers") {
                dirs_with_nested_workers.insert(p.to_owned());
            }
            cur = p;
        }
    }

    let mut ts_js_files_ci: FxHashMap<String, &str> = FxHashMap::default();
    for rel_path in discovered_files {
        let fname = rel_path.rsplit('/').next().unwrap_or(rel_path.as_str());
        let lower_fn = fname.to_ascii_lowercase();
        if !crate::scanner::should_skip_file_name(&lower_fn)
            && !lower_fn.ends_with(".d.ts")
            && !lower_fn.ends_with(".d.mts")
            && !lower_fn.ends_with(".d.cts")
            && (lower_fn.ends_with(".ts")
                || lower_fn.ends_with(".tsx")
                || lower_fn.ends_with(".mts")
                || lower_fn.ends_with(".cts")
                || lower_fn.ends_with(".js")
                || lower_fn.ends_with(".jsx")
                || lower_fn.ends_with(".mjs")
                || lower_fn.ends_with(".cjs"))
        {
            ts_js_files_ci.insert(rel_path.to_ascii_lowercase(), rel_path.as_str());
        }
    }

    // Pass 1: Manifest-backed projects (`.csproj`, `Cargo.toml`, `package.json`, `go.mod`, etc.).
    // Order by path-segment DFS `(parent_dir.split('/'), rel_path)` so directory tree traversal matches C#
    // (`"bundle"` < `"bundle-cpm-controller"`, and `"cf-worker/workers/..."` < `"cf-worker-rule-tree"`).
    let mut ordered_manifest_candidates: Vec<&String> = discovered_files.iter().collect();
    ordered_manifest_candidates.sort_by(|a, b| {
        parent_dir(a)
            .split('/')
            .cmp(parent_dir(b).split('/'))
            .then_with(|| a.as_str().cmp(b.as_str()))
    });
    for rel_path in ordered_manifest_candidates {
        if is_excluded_manifest_path(rel_path) {
            continue;
        }

        let filename = rel_path.rsplit('/').next().unwrap_or(rel_path);
        let lower = filename.to_ascii_lowercase();

        let kind = if lower.ends_with(".csproj")
            || lower.ends_with(".fsproj")
            || lower.ends_with(".vbproj")
        {
            if is_covered_by_solution(rel_path, &solution_roots)
                && !solution_csprojs.contains(&rel_path.to_ascii_lowercase())
            {
                continue;
            }
            ManifestKind::Csproj
        } else if lower == "cargo.toml" {
            ManifestKind::CargoToml
        } else if lower == "package.json" {
            ManifestKind::PackageJson
        } else if lower == "go.mod" {
            ManifestKind::GoMod
        } else if lower == "pyproject.toml" {
            ManifestKind::PyprojectToml
        } else if lower == "requirements.txt" {
            ManifestKind::RequirementsTxt
        } else if lower == "pom.xml" {
            ManifestKind::PomXml
        } else if lower == "build.gradle" || lower == "build.gradle.kts" {
            ManifestKind::Gradle
        } else if lower == "cmakelists.txt" {
            ManifestKind::CMakeLists
        } else if lower == "gemfile" {
            ManifestKind::Gemfile
        } else if lower == "package.swift" {
            ManifestKind::PackageSwift
        } else if lower == "build.sbt" {
            ManifestKind::BuildSbt
        } else if lower == "pubspec.yaml" {
            ManifestKind::PubspecYaml
        } else if lower == "mix.exs" {
            ManifestKind::MixExs
        } else {
            continue;
        };

        let abs_path = workspace_root.join(rel_path);
        let content = match std::fs::read_to_string(&abs_path) {
            Ok(c) => c,
            Err(e) => {
                result
                    .warnings
                    .push(format!("failed to read manifest '{rel_path}': {e}"));
                continue;
            }
        };

        let rel_dir = parent_dir(rel_path).to_owned();

        match kind {
            ManifestKind::Csproj => parse_csproj(
                rel_path,
                &rel_dir,
                filename,
                &content,
                &mut result,
                &mut seen_project_ids,
                &mut seen_workload_ids,
                &mut seen_packages,
                &mut pending_project_deps,
            ),
            ManifestKind::CargoToml => parse_cargo_toml(
                rel_path,
                &rel_dir,
                &content,
                &mut result,
                &mut seen_project_ids,
                &mut seen_workload_ids,
                &mut seen_packages,
                &mut pending_project_deps,
                &mut produced_pkg_names,
            ),
            ManifestKind::PackageJson => parse_package_json(
                workspace_root,
                rel_path,
                &rel_dir,
                &content,
                wrangler_dirs.contains(rel_dir.as_str()),
                ng_package_dirs.contains(rel_dir.as_str()),
                dirs_with_nested_workers.contains(rel_dir.as_str()),
                index_html_dirs.contains(rel_dir.as_str()),
                &wrangler_dirs,
                &package_json_dirs,
                &dir_files,
                &ts_js_files_ci,
                &mut result,
                &mut seen_project_ids,
                &mut seen_workload_ids,
                &mut seen_packages,
                &mut pending_project_deps,
                &mut produced_pkg_names,
            ),
            ManifestKind::GoMod => parse_go_mod(
                workspace_root,
                rel_path,
                &rel_dir,
                &content,
                &dir_files,
                &mut result,
                &mut seen_project_ids,
                &mut seen_workload_ids,
                &mut seen_packages,
                &mut pending_project_deps,
            ),
            ManifestKind::PyprojectToml => parse_pyproject_toml(
                workspace_root,
                rel_path,
                &rel_dir,
                &content,
                &mut result,
                &mut seen_project_ids,
                &mut seen_workload_ids,
                &mut seen_packages,
            ),
            ManifestKind::RequirementsTxt => parse_requirements_txt(
                workspace_root,
                rel_path,
                &rel_dir,
                &content,
                &mut result,
                &mut seen_project_ids,
                &mut seen_workload_ids,
                &mut seen_packages,
            ),
            ManifestKind::PomXml => parse_pom_xml(
                rel_path,
                &rel_dir,
                &content,
                &mut result,
                &mut seen_project_ids,
                &mut seen_workload_ids,
                &mut seen_packages,
            ),
            ManifestKind::Gradle => parse_gradle(
                workspace_root,
                rel_path,
                &rel_dir,
                &content,
                &mut result,
                &mut seen_project_ids,
                &mut seen_workload_ids,
                &mut seen_packages,
            ),
            ManifestKind::CMakeLists => parse_cmake_manifest(
                rel_path,
                &rel_dir,
                &content,
                &mut result,
                &mut seen_project_ids,
                &mut seen_workload_ids,
                &mut seen_packages,
            ),
            ManifestKind::Gemfile => parse_gemfile(
                rel_path,
                &rel_dir,
                &content,
                &mut result,
                &mut seen_project_ids,
                &mut seen_workload_ids,
                &mut seen_packages,
            ),
            ManifestKind::PackageSwift => parse_package_swift(
                rel_path,
                &rel_dir,
                &content,
                &mut result,
                &mut seen_project_ids,
                &mut seen_workload_ids,
                &mut seen_packages,
            ),
            ManifestKind::BuildSbt => parse_build_sbt(
                rel_path,
                &rel_dir,
                &content,
                &mut result,
                &mut seen_project_ids,
                &mut seen_workload_ids,
                &mut seen_packages,
            ),
            ManifestKind::PubspecYaml => parse_pubspec_yaml(
                rel_path,
                &rel_dir,
                &content,
                &mut result,
                &mut seen_project_ids,
                &mut seen_workload_ids,
                &mut seen_packages,
            ),
            ManifestKind::MixExs => parse_mix_exs(
                rel_path,
                &rel_dir,
                &content,
                &mut result,
                &mut seen_project_ids,
                &mut seen_workload_ids,
                &mut seen_packages,
            ),
        }
    }

    // Pass 1b: Cloudflare Workers & Pages project parser (`wrangler.toml`, `wrangler.jsonc`, `wrangler.json`).
    // Discovers standalone Workers/Pages, enriches coexisting `package.json` projects, emits `EntryPoint`
    // (`main`) and `Job` (`triggers.crons`), and resolves internal cross-worker `[[services]]` / `script_name`.
    cloudflare::discover_cloudflare_projects(
        workspace_root,
        wrangler_manifests,
        &mut result,
        &mut seen_project_ids,
        &mut seen_workload_ids,
        &mut seen_packages,
    );

    // Pass 1c: Terraform / OpenTofu / Terragrunt module directories (`.tf`, `.tofu`, `terragrunt.hcl`).
    let mut sorted_tf: Vec<(&str, &str)> = tf_manifests.into_iter().collect();
    sorted_tf.sort_unstable_by_key(|(d, _)| *d);
    for (tf_dir, manifest_rel) in sorted_tf {
        let proj_id = ids::project_id(tf_dir);
        if seen_project_ids.contains(&proj_id) {
            continue;
        }
        // Skip if already enclosed by another manifest-backed project (unless standalone module dir).
        let name = dir_basename_or_workspace(workspace_root, tf_dir);
        let role = NodeKind::Service;
        let workload_id = workload_id_for_project(role, tf_dir, &name);
        register_project(
            DiscoveredProject {
                id: proj_id,
                workload_id,
                name,
                package_name: None,
                rel_dir: tf_dir.to_owned(),
                manifest_path: manifest_rel.to_owned(),
                project_type: "terraform".to_owned(),
                language: "terraform".to_owned(),
                role,
            },
            &mut result,
            &mut seen_project_ids,
            &mut seen_workload_ids,
        );
    }

    // Pass 1d: Nx monorepo `project.json` projects (when not already backed by `package.json`).
    let mut sorted_nx: Vec<(&str, &str)> = nx_project_manifests.into_iter().collect();
    sorted_nx.sort_unstable_by_key(|(d, _)| *d);
    for (nx_dir, manifest_rel) in sorted_nx {
        let proj_id = ids::project_id(nx_dir);
        if seen_project_ids.contains(&proj_id) {
            continue;
        }
        let abs_manifest = workspace_root.join(manifest_rel);
        let Ok(content) = std::fs::read_to_string(&abs_manifest) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&content) else {
            continue;
        };
        // Require Nx project.json signature (`projectType`, `targets`, or `sourceRoot`).
        if val.get("projectType").is_none()
            && val.get("targets").is_none()
            && val.get("sourceRoot").is_none()
        {
            continue;
        }
        let pkg_name = val
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned);
        let name = pkg_name
            .clone()
            .unwrap_or_else(|| dir_basename_or_workspace(workspace_root, nx_dir));
        let proj_type_str = val
            .get("projectType")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let role = if proj_type_str.eq_ignore_ascii_case("library") {
            NodeKind::Library
        } else {
            NodeKind::App
        };
        let workload_id = workload_id_for_project(role, nx_dir, &name);
        register_project(
            DiscoveredProject {
                id: proj_id,
                workload_id,
                name,
                package_name: pkg_name,
                rel_dir: nx_dir.to_owned(),
                manifest_path: manifest_rel.to_owned(),
                project_type: "typescript".to_owned(),
                language: "typescript".to_owned(),
                role,
            },
            &mut result,
            &mut seen_project_ids,
            &mut seen_workload_ids,
        );
    }

    // Pass 1.5: Leaf nested `.git` repositories with no manifest-backed projects inside them
    // (matches C# `Layer2BoundariesAnalyzer.Scanning.cs` leaf nested git repo fallback).
    discover_leaf_nested_git_projects(
        workspace_root,
        discovered_files,
        &mut result,
        &mut seen_project_ids,
        &mut seen_workload_ids,
    );

    // Pass 2: Fallback `ScriptProjectParser` for uncovered directories containing loose scripts
    // (matches C# `ScriptProjectParser.cs`).
    discover_fallback_script_projects(
        &dir_files,
        &mut result,
        &mut seen_project_ids,
        &mut seen_workload_ids,
    );

    // Pass 2.5: Discover external sibling libraries (`../libs/*`, `../integrations/libs/*`, etc.)
    // referenced by unresolved package dependencies (matching C# `Layer2BoundariesAnalyzer.ScanSiblingLibrariesAsync`).
    discover_sibling_libraries(
        workspace_root,
        &pending_project_deps,
        &mut result,
        &mut seen_project_ids,
        &mut seen_workload_ids,
        &mut produced_pkg_names,
    );

    // Resolve pending inter-project dependencies (by normalized dir, project name, or produced package name).
    // Emit both `Project -[:DEPENDS_ON]-> Project` and `Workload -[:DEPENDS_ON]-> Workload`
    // (plus `TestSuite -[:TESTS]-> Workload` for test projects).
    // Normalize project names to folder names when unambiguous (matching C# Layer2BoundariesAnalyzer)
    // BEFORE building `name_to_idx` so package references matching folder names (e.g. `typeorm`, `redis`) resolve.
    let conventions = crate::conventions::WorkspaceConventions::load(workspace_root);
        normalize_project_folder_names(
        &mut result.projects,
        &mut result.nodes,
        &mut result.edges,
        &conventions,
    );
    populate_project_secondary_roles(&result.projects, &result.packages_by_project, &mut result.nodes, &result.edges);

    let id_to_idx: FxHashMap<&str, usize> = result
        .projects
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id.as_str(), i))
        .collect();
    let dir_to_idx: FxHashMap<&str, usize> = result
        .projects
        .iter()
        .enumerate()
        .map(|(i, p)| (p.rel_dir.as_str(), i))
        .collect();
    let name_to_idx: FxHashMap<String, usize> = result
        .projects
        .iter()
        .enumerate()
        .map(|(i, p)| (p.name.to_ascii_lowercase(), i))
        .collect();
    let produced_pkg_to_idx: FxHashMap<String, usize> = produced_pkg_names
        .into_iter()
        .filter_map(|(pkg_lower, proj_id)| {
            id_to_idx.get(proj_id.as_str()).map(|&idx| (pkg_lower, idx))
        })
        .collect();

    let mut dedup_pkg_ids: FxHashSet<String> = FxHashSet::default();
    result.nodes.retain(|n| {
        if n.kind == NodeKind::Package {
            dedup_pkg_ids.insert(n.id.clone())
        } else {
            true
        }
    });

    let mut seen_proj_dep_pairs: FxHashSet<(usize, usize)> = FxHashSet::default();
    let mut resolved_dep_edges: Vec<ExtractedEdge> = Vec::with_capacity(pending_project_deps.len() * 2);
    for dep in pending_project_deps {
        let Some(&from_idx) = id_to_idx.get(dep.from_id.as_str()) else {
            continue;
        };
        let target_norm = ids::normalize_path(&dep.target);
        let target_trimmed = target_norm.trim_end_matches('/');
        let target_lower = target_trimmed.to_ascii_lowercase();
        let to_idx_opt = dir_to_idx
            .get(target_trimmed)
            .copied()
            .or_else(|| produced_pkg_to_idx.get(&target_lower).copied())
            .or_else(|| name_to_idx.get(&target_lower).copied());

        if let Some(to_idx) = to_idx_opt
            && from_idx != to_idx && seen_proj_dep_pairs.insert((from_idx, to_idx)) {
                let from_proj = &result.projects[from_idx];
                let to_proj = &result.projects[to_idx];
                let mut proj_edge =
                    ExtractedEdge::new(&from_proj.id, &to_proj.id, RelationshipKind::DependsOn)
                        .with_prop("category", "library")
                        .with_prop("dependency_type", "library");
                if dep.reason != "tsconfig_path" {
                    proj_edge = proj_edge
                        .with_prop("reason", dep.reason)
                        .with_prop("source_dep", dep.source_dep.as_str());
                }
                resolved_dep_edges.push(proj_edge);
                if from_proj.workload_id != to_proj.workload_id {
                    let wl_rel = if from_proj.role == NodeKind::TestSuite {
                        RelationshipKind::Tests
                    } else {
                        RelationshipKind::DependsOn
                    };
                    resolved_dep_edges.push(ExtractedEdge::new(
                        &from_proj.workload_id,
                        &to_proj.workload_id,
                        wl_rel,
                    ));
                }
            }
    }
    result.edges.append(&mut resolved_dep_edges);

    // Link nested sub-projects (`CONTAINS`, plus `DEPENDS_ON` from non-C# non-library parent to nested library,
    // matching C# `Layer2BoundariesAnalyzer.LinkNestedSubProjects`).
    link_nested_subprojects(
        &result.projects,
        &mut result.edges,
        &mut seen_proj_dep_pairs,
    );

    // Order `result.projects` topologically (dependencies & shared libraries first, matching C# Layer 3).
    order_projects_topologically(&mut result.projects, &seen_proj_dep_pairs);

    result
}

/// Parses `.slnx` and `.sln` solution files to collect declared `.csproj` paths.
fn collect_solution_projects(
    workspace_root: &Path,
    discovered_files: &[String],
) -> (Vec<String>, FxHashSet<String>) {
    let mut roots: Vec<String> = Vec::new();
    let mut csprojs: FxHashSet<String> = FxHashSet::default();

    for rel_path in discovered_files {
        if is_excluded_manifest_path(rel_path) {
            continue;
        }
        let lower = rel_path.to_ascii_lowercase();
        let is_slnx = lower.ends_with(".slnx");
        let is_sln = lower.ends_with(".sln");
        if !is_slnx && !is_sln {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(workspace_root.join(rel_path)) else {
            continue;
        };
        let sln_dir = parent_dir(rel_path);
        let before = csprojs.len();

        if is_slnx {
            for line in content.lines() {
                let trimmed = line.trim();
                if trimmed.contains("<Project")
                    && let Some(p) = extract_xml_attr(trimmed, "Path") {
                        let norm = ids::normalize_path(p);
                        let norm_lower = norm.to_ascii_lowercase();
                        if norm_lower.ends_with(".csproj")
    || norm_lower.ends_with(".fsproj")
    || norm_lower.ends_with(".vbproj")
{
                            let resolved = resolve_relative_dir(sln_dir, &norm);
                            csprojs.insert(resolved.to_ascii_lowercase());
                        }
                    }
            }
        } else {
            // Classic `.sln` format: Project("{GUID}") = "Name", "path\to\Proj.csproj", "{GUID}"
            for line in content.lines() {
                let trimmed = line.trim();
                if !trimmed.starts_with("Project(") {
                    continue;
                }
                let Some((_, rhs)) = trimmed.split_once('=') else {
                    continue;
                };
                let mut parts = rhs.split(',');
                let _name = parts.next();
                if let Some(path_part) = parts.next() {
                    let cleaned = path_part.trim().trim_matches('"');
                    let norm = ids::normalize_path(cleaned);
                    let norm_lower = norm.to_ascii_lowercase();
                    if norm_lower.ends_with(".csproj")
    || norm_lower.ends_with(".fsproj")
    || norm_lower.ends_with(".vbproj")
{
                        let resolved = resolve_relative_dir(sln_dir, &norm);
                        csprojs.insert(resolved.to_ascii_lowercase());
                    }
                }
            }
        }

        if csprojs.len() > before {
            roots.push(sln_dir.to_owned());
        }
    }

    (roots, csprojs)
}

#[inline]
fn is_covered_by_solution(rel_path: &str, solution_roots: &[String]) -> bool {
    for root in solution_roots {
        if root.is_empty() {
            return true;
        }
        if rel_path.starts_with(root.as_str())
            && rel_path.as_bytes().get(root.len()) == Some(&b'/')
        {
            return true;
        }
    }
    false
}

#[derive(Clone, Copy)]
enum ManifestKind {
    Csproj,
    CargoToml,
    PackageJson,
    GoMod,
    PyprojectToml,
    RequirementsTxt,
    PomXml,
    Gradle,
    CMakeLists,
    Gemfile,
    PackageSwift,
    BuildSbt,
    PubspecYaml,
    MixExs,
}

fn register_project(
    proj: DiscoveredProject,
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
) -> bool {
    if !seen_project_ids.insert(proj.id.clone()) {
        return false;
    }
    let eff_project_type = if proj.project_type == "script" {
        "script"
    } else {
        proj.language.as_str()
    };
    let is_library = matches!(proj.role, NodeKind::Library | NodeKind::SharedLibrary);
    let is_test = matches!(proj.role, NodeKind::TestSuite | NodeKind::Test);
    let primary_role = if is_library {
        "Library"
    } else if is_test {
        "Test"
    } else {
        proj.role.label()
    };
    let csharp_role = match proj.role {
        NodeKind::App => "FrontendApp",
        NodeKind::Library | NodeKind::SharedLibrary => "SharedLibrary",
        NodeKind::TestSuite | NodeKind::Test => "Test",
        _ => proj.role.label(),
    };
    let entity_type = match proj.role {
        NodeKind::App => "app",
        NodeKind::Worker => "worker",
        NodeKind::CliTool => "cli",
        NodeKind::Library | NodeKind::SharedLibrary => "library",
        NodeKind::TestSuite | NodeKind::Test => "test",
        _ => "service",
    };

    let (layer_id, layer_name, layer_order, layer_color, layer_icon) = if is_test {
        ("layer_tests", "Tests & Verification", 4, "#94a3b8", "🧪")
    } else if is_library {
        ("layer_foundation", "Storage & Foundation", 3, "#34d399", "🗄️")
    } else if matches!(proj.role, NodeKind::App | NodeKind::CliTool) {
        ("layer_ingress", "Ingress", 0, "#fbbf24", "⚡")
    } else {
        ("layer_components", "Components", 1, "#c084fc", "🧩")
    };

    let mut node = ExtractedNode::new(&proj.id, NodeKind::Project, &proj.name)
        .with_path(&proj.rel_dir)
        .with_prop("project_type", eff_project_type)
        .with_prop("language", proj.language.as_str())
        .with_prop("role", csharp_role)
        .with_prop("archetype", csharp_role)
        .with_prop("primary_role", primary_role)
        .with_prop("entity_kind", primary_role)
        .with_prop("project_kind", primary_role)
        .with_prop("kind", primary_role)
        .with_prop("entity_type", entity_type)
        .with_prop("is_library", is_library)
        .with_prop("is_test", is_test)
        .with_prop("is_semantic_entity", false)
        .with_prop("external_apis", serde_json::json!([]))
        .with_prop("sub_kind", "None")
        .with_prop("layer", layer_id)
        .with_prop("layerId", layer_id)
        .with_prop("layerName", layer_name)
        .with_prop("layerOrder", layer_order)
        .with_prop("layerColor", layer_color)
        .with_prop("layerIcon", layer_icon);
    let explicit_pkg = proj.package_name.as_deref().filter(|s| !s.is_empty());
    let fallback_dir_pkg = if proj.rel_dir.is_empty() {
        proj.name.as_str()
    } else {
        dir_basename(&proj.rel_dir)
    };
    let produced_pkg = explicit_pkg.unwrap_or(fallback_dir_pkg);
    if let Some(ref pkg) = proj.package_name {
        node.set_prop("package_name", pkg.as_str());
    }
    if !produced_pkg.is_empty()
        && proj.project_type != "script"
        && proj.name != "scratch"
        && (proj.language != "python" || explicit_pkg.is_some())
        && (explicit_pkg.is_some() || !is_generic_folder_name(produced_pkg))
    {
        let eco = match proj.language.as_str() {
            "typescript" | "javascript" => {
                if explicit_pkg.is_some() {
                    "npm"
                } else {
                    proj.language.as_str()
                }
            }
            "csharp" | "fsharp" | "vbnet" => "nuget",
            "rust" => "rust",
            "go" => "go",
            "python" => "pip",
            "java" | "kotlin" => {
                if proj.project_type == "gradle" {
                    "gradle"
                } else {
                    "maven"
                }
            }
            "php" => "composer",
            "terraform" => "terraform",
            _ => "pkg",
        };
        let pkg_id = ids::package_id(eco, produced_pkg);
        let default_pkg_ver = if eco == "go" { "unknown" } else { "1.0.0" };
        result.nodes.push(
            ExtractedNode::new(&pkg_id, NodeKind::Package, produced_pkg)
                .with_path(&proj.rel_dir)
                .with_prop("ecosystem", eco)
                .with_prop("is_internal", true)
                .with_prop("is_external", false)
                .with_prop("archetype", "Unclassified")
                .with_prop("version", default_pkg_ver),
        );
        result.edges.push(ExtractedEdge::new(
            &proj.id,
            &pkg_id,
            RelationshipKind::Produces,
        ));
        result.edges.push(ExtractedEdge::new(
            &pkg_id,
            &proj.id,
            RelationshipKind::ImplementedBy,
        ));
    }
    result.nodes.push(node);

    // Materialize matching concrete workload/module node (Library, CliTool, TestSuite, Service, App)
    // attached under `SemanticStructure` (`ws:sem`) matching C# Layer 4 canonical hierarchy.
    if seen_workload_ids.insert(proj.workload_id.clone()) {
        let wl_name = proj.name.to_ascii_lowercase();
        let wl_node = ExtractedNode::new(&proj.workload_id, proj.role, wl_name)
            .with_path(&proj.rel_dir)
            .with_prop("project_type", eff_project_type)
            .with_prop("role", csharp_role)
            .with_prop("primary_role", primary_role)
            .with_prop("is_library", is_library)
            .with_prop("project_id", proj.id.as_str())
            .with_prop("raw_name", proj.name.as_str());
        result.nodes.push(wl_node);
        result.edges.push(ExtractedEdge::new(
            format!("{}:sem", ids::workspace_id()),
            &proj.workload_id,
            RelationshipKind::Contains,
        ));
    }
    result.edges.push(ExtractedEdge::new(
        &proj.workload_id,
        &proj.id,
        RelationshipKind::ImplementedBy,
    ));
    result.edges.push(ExtractedEdge::new(
        &proj.workload_id,
        &proj.id,
        RelationshipKind::BelongsTo,
    ));

    result.projects.push(proj);
    true
}

