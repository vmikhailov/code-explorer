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
}

/// Fast directory-prefix index mapping any relative file path to its nearest enclosing project.
pub struct ProjectIndex {
    /// Projects keyed by normalized relative directory (`""` for workspace root).
    by_dir: FxHashMap<String, usize>,
    projects: Vec<DiscoveredProject>,
}

impl ProjectIndex {
    pub fn new(projects: Vec<DiscoveredProject>) -> Self {
        let mut by_dir = FxHashMap::with_capacity_and_hasher(projects.len(), Default::default());
        for (i, p) in projects.iter().enumerate() {
            // Keep first discovered manifest per directory (prefer primary build manifest).
            by_dir.entry(p.rel_dir.clone()).or_insert(i);
        }
        Self { by_dir, projects }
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

    /// Returns `true` if any discovered project matches `worker_name` (by `package_name` or `name`, case-insensitive).
    pub fn has_worker_name(&self, worker_name: &str) -> bool {
        self.projects.iter().any(|p| {
            p.package_name
                .as_deref()
                .is_some_and(|pn| pn.eq_ignore_ascii_case(worker_name))
                || p.name.eq_ignore_ascii_case(worker_name)
        })
    }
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
    let mut pending_project_deps: Vec<(String, String)> = Vec::new(); // (from_proj_id, target_rel_dir_or_name)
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

    // Pass 1: Manifest-backed projects (`.csproj`, `Cargo.toml`, `package.json`, `go.mod`, etc.).
    for rel_path in discovered_files {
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

    // Resolve pending inter-project dependencies (by normalized dir, project name, or produced package name).
    // Emit both `Project -[:DEPENDS_ON]-> Project` and `Workload -[:DEPENDS_ON]-> Workload`
    // (plus `TestSuite -[:TESTS]-> Workload` for test projects).
    // Normalize project names to folder names when unambiguous (matching C# Layer2BoundariesAnalyzer)
    // BEFORE building `name_to_idx` so package references matching folder names (e.g. `typeorm`, `redis`) resolve.
    let conventions = crate::conventions::WorkspaceConventions::load(workspace_root);
    normalize_project_folder_names(&mut result.projects, &mut result.nodes, &conventions);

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

    let mut seen_proj_dep_pairs: FxHashSet<(usize, usize)> = FxHashSet::default();
    let mut resolved_dep_edges: Vec<ExtractedEdge> = Vec::with_capacity(pending_project_deps.len() * 2);
    for (from_id, target) in pending_project_deps {
        let Some(&from_idx) = id_to_idx.get(from_id.as_str()) else {
            continue;
        };
        let target_norm = ids::normalize_path(&target);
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
                resolved_dep_edges.push(ExtractedEdge::new(
                    &from_proj.id,
                    &to_proj.id,
                    RelationshipKind::DependsOn,
                ));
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
    let mut node = ExtractedNode::new(&proj.id, NodeKind::Project, &proj.name)
        .with_path(&proj.rel_dir)
        .with_prop("project_type", eff_project_type)
        .with_prop("build_system", proj.project_type.as_str())
        .with_prop("language", proj.language.as_str())
        .with_prop("role", proj.role.label());
    let produced_pkg = proj
        .package_name
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(proj.name.as_str());
    if let Some(ref pkg) = proj.package_name {
        node.set_prop("package_name", pkg.as_str());
    }
    if !produced_pkg.is_empty()
        && proj.project_type != "script"
        && proj.name != "scratch"
    {
        let eco = match proj.language.as_str() {
            "typescript" | "javascript" => "npm",
            "csharp" => "nuget",
            "rust" => "cargo",
            "go" => "go",
            "python" => "pypi",
            "java" => "maven",
            "php" => "composer",
            "terraform" => "terraform",
            _ => "pkg",
        };
        let pkg_id = ids::package_id(eco, produced_pkg);
        result.nodes.push(
            ExtractedNode::new(&pkg_id, NodeKind::Package, produced_pkg)
                .with_prop("ecosystem", eco)
                .with_prop("is_local", true),
        );
        result.edges.push(ExtractedEdge::new(
            &proj.id,
            &pkg_id,
            RelationshipKind::Produces,
        ));
    }
    result.nodes.push(node);

    // Materialize matching concrete workload/module node (Library, CliTool, TestSuite, Service, App)
    // attached under `SemanticStructure` (`ws:sem`) matching C# Layer 4 canonical hierarchy.
    if seen_workload_ids.insert(proj.workload_id.clone()) {
        let wl_name = proj.name.to_ascii_lowercase();
        let mut wl_node = ExtractedNode::new(&proj.workload_id, proj.role, wl_name)
            .with_path(&proj.rel_dir)
            .with_prop("project_type", eff_project_type)
            .with_prop("build_system", proj.project_type.as_str())
            .with_prop("language", proj.language.as_str())
            .with_prop("role", proj.role.label());
        if let Some(ref pkg) = proj.package_name {
            wl_node.set_prop("package_name", pkg.as_str());
        }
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

