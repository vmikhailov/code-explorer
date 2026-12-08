use std::path::Path;

use ce_ontology::NodeKind;
use rustc_hash::{FxHashMap, FxHashSet};

use std::cmp::Reverse;
use super::*;

pub(super) fn classify_go_project(
    workspace_root: &Path,
    rel_dir: &str,
    proj_name: &str,
    requires: &[(String, String)],
    dir_files: &FxHashMap<&str, Vec<&str>>,
) -> NodeKind {
    let norm_name = proj_name.to_ascii_lowercase();
    let norm_rel_path = format!("/{}/", rel_dir.trim_matches('/').to_ascii_lowercase());

    if norm_rel_path.contains("/qa/")
        || norm_rel_path.contains("/test/")
        || norm_rel_path.contains("/tests/")
        || norm_rel_path.contains("/e2e/")
        || norm_name.ends_with("-test")
        || norm_name.ends_with("-tests")
        || norm_name.ends_with("_test")
    {
        return NodeKind::TestSuite;
    }

    if norm_name.ends_with("-cli")
        || norm_name.ends_with("_cli")
        || norm_name == "cli"
        || norm_rel_path.contains("/cli/")
    {
        return NodeKind::CliTool;
    }

    if norm_name.ends_with("-worker")
        || norm_name.ends_with("_worker")
        || norm_name.ends_with("-consumer")
        || norm_name.ends_with("-scheduler")
    {
        return NodeKind::Worker;
    }

    let has_main_go = find_main_go_file(workspace_root, rel_dir, dir_files).is_some()
        || dir_files.keys().any(|d| {
            let prefix = if rel_dir.is_empty() {
                "cmd/".to_owned()
            } else {
                format!("{rel_dir}/cmd/")
            };
            d.starts_with(prefix.as_str())
                && find_main_go_file(workspace_root, d, dir_files).is_some()
        });
    let has_service_dep = requires.iter().any(|(pkg, _)| {
        let p = pkg.to_ascii_lowercase();
        p.contains("google.golang.org/grpc")
            || p.contains("gin-gonic/gin")
            || p.contains("labstack/echo")
            || p.contains("gofiber/fiber")
            || p.contains("gorilla/mux")
            || p.contains("go-chi/chi")
            || p.contains("cloud.google.com/go/pubsub")
            || p.contains("streadway/amqp")
            || p.contains("rabbitmq/amqp091-go")
            || p.contains("segmentio/kafka-go")
    });

    if has_main_go || has_service_dep {
        return NodeKind::Service;
    }

    NodeKind::Library
}

pub(super) fn find_main_go_file(
    workspace_root: &Path,
    rel_dir: &str,
    dir_files: &FxHashMap<&str, Vec<&str>>,
) -> Option<String> {
    let files = dir_files.get(rel_dir)?;
    for &f in files {
        let fname = f.rsplit('/').next().unwrap_or(f);
        if fname.eq_ignore_ascii_case("main.go") {
            return Some(f.to_owned());
        }
    }
    let mut go_files: Vec<&str> = files
        .iter()
        .copied()
        .filter(|f| {
            let lower = f.to_ascii_lowercase();
            lower.ends_with(".go") && !lower.ends_with("_test.go")
        })
        .collect();
    go_files.sort_unstable();
    for f in go_files {
        if let Ok(text) = std::fs::read_to_string(workspace_root.join(f))
            && text.contains("package main") && text.contains("func main()") {
                return Some(f.to_owned());
            }
    }
    None
}

/// Matches C# `GoProjectParser.GetAdditionalProjects`:
/// discovers secondary `package main` + `func main()` entry-point sub-projects inside a Go module.
#[allow(clippy::too_many_arguments)]
pub(super) fn discover_go_additional_projects(
    workspace_root: &Path,
    module_rel_dir: &str,
    parent_proj_id: &str,
    dir_files: &FxHashMap<&str, Vec<&str>>,
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
    pending_deps: &mut Vec<PendingProjectDep>,
) {
    const IGNORED_SUBDIRS: &[&str] = &[
        "cmd",
        "vendor",
        ".git",
        ".codeexplorer",
        "tests",
        "test",
        "testing",
        "common",
        "lib",
        "pkg",
        "portal",
        "scripts",
        "docs",
    ];

    let prefix = if module_rel_dir.is_empty() {
        String::new()
    } else {
        format!("{module_rel_dir}/")
    };

    let mut candidate_dirs: Vec<(&str, &str)> = Vec::new(); // (sub_rel_dir, name)
    for &d in dir_files.keys() {
        if d == module_rel_dir {
            continue;
        }
        let Some(rest) = d.strip_prefix(prefix.as_str()) else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }
        let segs: Vec<&str> = rest.split('/').collect();
        if segs.len() == 2 && segs[0].eq_ignore_ascii_case("cmd") {
            candidate_dirs.push((d, segs[1]));
        } else if segs.len() == 1 {
            let lower = segs[0].to_ascii_lowercase();
            if !IGNORED_SUBDIRS.contains(&lower.as_str()) {
                candidate_dirs.push((d, segs[0]));
            }
        }
    }
    candidate_dirs.sort_unstable_by_key(|(d, _)| *d);

    let mut found: Vec<(String, String, String)> = Vec::new(); // (name, sub_dir, entry_file)
    let mut seen_names: FxHashSet<String> = FxHashSet::default();
    for (sub_dir, name) in candidate_dirs {
        if let Some(entry_file) = find_main_go_file(workspace_root, sub_dir, dir_files)
            && seen_names.insert(name.to_ascii_lowercase()) {
                found.push((name.to_owned(), sub_dir.to_owned(), entry_file));
            }
    }

    // Standard single-binary Go module layout (`go.mod` + `cmd/<app>/main.go` with no root `main.go`):
    // keep as one unified module project rather than detaching `cmd/<app>/main.go`.
    if found.len() == 1 && find_main_go_file(workspace_root, module_rel_dir, dir_files).is_none() {
        return;
    }

    for (name, _sub_dir, entry_file) in found {
        let lower = name.to_ascii_lowercase();
        let is_worker = lower.contains("worker")
            || lower.contains("consumer")
            || lower.contains("job")
            || lower.contains("queue");
        let is_cli = (lower.contains("cli")
            || lower.contains("tool")
            || lower.contains("migrat")
            || lower.contains("gen")
            || lower.contains("patch")
            || lower.contains("swagger"))
            && !lower.contains("server")
            && !lower.contains("service");

        let role = if is_cli {
            NodeKind::CliTool
        } else if is_worker {
            NodeKind::Worker
        } else {
            NodeKind::Service
        };
        let proj_id = ids::project_id(&entry_file);
        let workload_id = workload_id_for_project(role, &entry_file, &name);
        if register_project(
            DiscoveredProject {
                id: proj_id.clone(),
                workload_id,
                name,
                package_name: None,
                rel_dir: entry_file.clone(),
                manifest_path: entry_file,
                project_type: "go".to_owned(),
                language: "go".to_owned(),
                role,
            },
            result,
            seen_project_ids,
            seen_workload_ids,
        ) {
            pending_deps.push(PendingProjectDep {
                from_id: proj_id,
                target: module_rel_dir.to_owned(),
                reason: "local_project_ref",
                source_dep: module_rel_dir.to_owned(),
            });
            let _ = parent_proj_id;
        }
    }
}

/// Pass 1.5: Discovers leaf nested `.git` repositories that contain parseable code/scripts
/// but have no manifest-backed projects inside them (matches C# `Layer2BoundariesAnalyzer.Scanning.cs`).
pub(super) fn discover_leaf_nested_git_projects(
    workspace_root: &Path,
    discovered_files: &[String],
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
) {
    // Collect all unique non-root ancestor directories of discovered files.
    let mut all_dirs: FxHashSet<&str> = FxHashSet::default();
    for rel_path in discovered_files {
        let mut d = parent_dir(rel_path);
        while !d.is_empty() {
            if !all_dirs.insert(d) {
                break;
            }
            d = parent_dir(d);
        }
    }

    // Identify non-root directories with a `.git` entry on disk.
    let mut git_roots: Vec<&str> = all_dirs
        .into_iter()
        .filter(|d| !is_excluded_manifest_path(&format!("{d}/_")) && workspace_root.join(d).join(".git").exists())
        .collect();
    git_roots.sort_unstable();

    if git_roots.is_empty() {
        return;
    }

    // Keep only leaf nested `.git` repos (no descendant nested `.git` repo).
    let leaf_git_roots: Vec<&str> = git_roots
        .iter()
        .copied()
        .filter(|&d| {
            let prefix = format!("{d}/");
            !git_roots.iter().any(|&other| other != d && other.starts_with(prefix.as_str()))
        })
        .collect();

    for git_dir in leaf_git_roots {
        let prefix = format!("{git_dir}/");
        let already_has_project = result.projects.iter().any(|p| {
            p.rel_dir.eq_ignore_ascii_case(git_dir)
                || p.rel_dir.starts_with(prefix.as_str())
        });
        if already_has_project {
            continue;
        }

        // Count source/script files in subtree to determine dominant language.
        let mut lang_counts: FxHashMap<&'static str, usize> = FxHashMap::default();
        for rel_path in discovered_files {
            if !rel_path.starts_with(prefix.as_str()) {
                continue;
            }
            if let Some(lang) = classify_source_ext_for_nested_git(rel_path) {
                *lang_counts.entry(lang).or_insert(0) += 1;
            }
        }
        let Some((&dominant_lang, _)) = lang_counts
            .iter()
            .max_by_key(|(lang, count)| (**count, Reverse(**lang)))
        else {
            continue;
        };

        let name = dir_basename(git_dir).to_owned();
        let proj_id = ids::project_id(git_dir);
        // Python nested repos default to Library (matching C# `PythonProjectParser`),
        // JS/TS/other nested repos fall through to Service (matching C# `ProjectEntityClassifierRegistry`).
        let role = if dominant_lang == "python" {
            NodeKind::Library
        } else {
            NodeKind::Service
        };
        let workload_id = workload_id_for_project(role, git_dir, &name);
        register_project(
            DiscoveredProject {
                id: proj_id,
                workload_id,
                name,
                package_name: None,
                rel_dir: git_dir.to_owned(),
                manifest_path: git_dir.to_owned(),
                project_type: dominant_lang.to_owned(),
                language: dominant_lang.to_owned(),
                role,
            },
            result,
            seen_project_ids,
            seen_workload_ids,
        );
    }
}

pub(super) fn classify_source_ext_for_nested_git(rel_path: &str) -> Option<&'static str> {
    let lower = rel_path.to_ascii_lowercase();
    if lower.ends_with(".py") {
        Some("python")
    } else if lower.ends_with(".ts") || lower.ends_with(".tsx") || lower.ends_with(".mts") || lower.ends_with(".cts") {
        Some("typescript")
    } else if lower.ends_with(".js") || lower.ends_with(".jsx") || lower.ends_with(".mjs") || lower.ends_with(".cjs") {
        Some("javascript")
    } else if lower.ends_with(".go") {
        Some("go")
    } else if lower.ends_with(".cs") {
        Some("csharp")
    } else if lower.ends_with(".rs") {
        Some("rust")
    } else if lower.ends_with(".java") {
        Some("java")
    } else {
        None
    }
}

pub(super) fn is_script_file(rel_path: &str) -> bool {
    let lower = rel_path.to_ascii_lowercase();
    lower.ends_with(".ps1")
        || lower.ends_with(".sh")
        || lower.ends_with(".bash")
        || lower.ends_with(".zsh")
        || lower.ends_with(".py")
        || lower.ends_with(".rb")
        || lower.ends_with(".bat")
        || lower.ends_with(".cmd")
}

pub(super) fn is_non_script_source_file(rel_path: &str) -> bool {
    let lower = rel_path.to_ascii_lowercase();
    lower.ends_with(".ts")
        || lower.ends_with(".tsx")
        || lower.ends_with(".mts")
        || lower.ends_with(".cts")
        || lower.ends_with(".js")
        || lower.ends_with(".jsx")
        || lower.ends_with(".mjs")
        || lower.ends_with(".cjs")
        || lower.ends_with(".cs")
        || lower.ends_with(".java")
        || lower.ends_with(".kt")
        || lower.ends_with(".go")
        || lower.ends_with(".rs")
        || lower.ends_with(".php")
        || lower.ends_with(".phtml")
        || lower.ends_with(".pl")
        || lower.ends_with(".pm")
}

/// Pass 2: Fallback `ScriptProjectParser` for uncovered directories containing loose scripts
/// (`.ps1`, `.sh`, `.py`, `.rb`, `.bat`, `.cmd`) where `script_count >= non_script_source_count`.
pub(super) fn discover_fallback_script_projects(
    dir_files: &FxHashMap<&str, Vec<&str>>,
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
) {
    // If there is a root non-script project, C# skips fallback script discovery.
    let has_root_owner = result.projects.iter().any(|p| p.rel_dir.is_empty());
    if has_root_owner {
        return;
    }

    let mut covered_dirs: Vec<(String, String)> = result
        .projects
        .iter()
        .filter(|p| !p.rel_dir.is_empty())
        .map(|p| {
            let exact = p.rel_dir.clone();
            let prefix = format!("{}/", p.rel_dir.trim_end_matches('/'));
            (exact, prefix)
        })
        .collect();

    let mut sorted_dirs: Vec<&str> = dir_files.keys().copied().collect();
    sorted_dirs.sort_unstable();

    for rel_dir in sorted_dirs {
        if rel_dir.is_empty() {
            continue;
        }
        if is_excluded_manifest_path(&format!("{rel_dir}/_")) {
            continue;
        }
        let dir_prefix = format!("{}/", rel_dir.trim_end_matches('/'));
        let is_covered = covered_dirs.iter().any(|(exact, prefix)| {
            rel_dir.eq_ignore_ascii_case(exact)
                || rel_dir.starts_with(prefix.as_str())
                || exact.starts_with(dir_prefix.as_str())
        });
        if is_covered {
            continue;
        }

        let Some(files) = dir_files.get(rel_dir) else {
            continue;
        };
        let script_count = files.iter().filter(|&&f| is_script_file(f)).count();
        if script_count == 0 {
            continue;
        }
        let non_script_count = files
            .iter()
            .filter(|&&f| is_non_script_source_file(f))
            .count();
        if script_count < non_script_count {
            continue;
        }

        let base = dir_basename(rel_dir);
        let lower_base = base.to_ascii_lowercase();
        let name = if lower_base.ends_with("scripts") || lower_base.ends_with("script") {
            base.to_owned()
        } else {
            format!("{base}.Scripts")
        };
        let proj_id = ids::project_id(rel_dir);
        let role = NodeKind::CliTool;
        let workload_id = workload_id_for_project(role, rel_dir, &name);
        let manifest_path = files
            .iter()
            .copied()
            .find(|f| is_script_file(f))
            .unwrap_or(rel_dir)
            .to_owned();
        if register_project(
            DiscoveredProject {
                id: proj_id,
                workload_id,
                name,
                package_name: None,
                rel_dir: rel_dir.to_owned(),
                manifest_path,
                project_type: "script".to_owned(),
                language: "script".to_owned(),
                role,
            },
            result,
            seen_project_ids,
            seen_workload_ids,
        ) {
            covered_dirs.push((rel_dir.to_owned(), dir_prefix));
        }
    }
}

/// Pass 2.5: Discovers sibling libraries outside `workspace_root` (`../libs/*`, `../libraries/*`,
/// `../packages/*`, `../shared/*`, `../integrations/libs/*`) whose produced package or relative
/// path is referenced by workspace projects (matching C# `Layer2BoundariesAnalyzer.ScanSiblingLibrariesAsync`).
pub(super) fn discover_sibling_libraries(
    workspace_root: &Path,
    pending_deps: &[PendingProjectDep],
    result: &mut ProjectDiscoveryResult,
    seen_project_ids: &mut FxHashSet<String>,
    seen_workload_ids: &mut FxHashSet<String>,
    produced_pkg_names: &mut Vec<(String, String)>,
) {
    if pending_deps.is_empty() {
        return;
    }
    let Some(parent_dir) = workspace_root.parent() else {
        return;
    };
    let known_pkgs: FxHashSet<&str> = produced_pkg_names
        .iter()
        .map(|(n, _)| n.as_str())
        .collect();
    let known_dirs: FxHashSet<&str> = result
        .projects
        .iter()
        .map(|p| p.rel_dir.as_str())
        .collect();

    let mut wanted_targets: FxHashSet<String> = FxHashSet::default();
    for dep in pending_deps {
        let lower = dep.target.to_ascii_lowercase();
        if !known_pkgs.contains(lower.as_str()) && !known_dirs.contains(dep.target.as_str()) {
            wanted_targets.insert(lower);
        }
    }
    if wanted_targets.is_empty() {
        return;
    }

    const SIBLING_LIB_ROOTS: &[&str] = &[
        "libs",
        "libraries",
        "packages",
        "shared",
        "integrations/libs",
    ];
    for &rel_lib_root in SIBLING_LIB_ROOTS {
        let abs_lib_root = parent_dir.join(rel_lib_root);
        if !abs_lib_root.is_dir() || abs_lib_root.starts_with(workspace_root) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&abs_lib_root) else {
            continue;
        };
        let mut sub_dirs: Vec<std::path::PathBuf> = entries
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| p.is_dir())
            .collect();
        sub_dirs.sort_unstable();

        for sub_dir in sub_dirs {
            let Some(folder_name) = sub_dir.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let rel_dir = format!("../{rel_lib_root}/{folder_name}");
            let pkg_json_path = sub_dir.join("package.json");
            if !pkg_json_path.is_file() {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(&pkg_json_path) else {
                continue;
            };
            let Ok(val) = serde_json::from_str::<serde_json::Value>(&content) else {
                continue;
            };
            let raw_pkg_name = val
                .get("name")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let matches_pkg = raw_pkg_name
                .is_some_and(|pn| wanted_targets.contains(&pn.to_ascii_lowercase()));
            let matches_dir = wanted_targets.contains(&rel_dir.to_ascii_lowercase());
            if !matches_pkg && !matches_dir {
                continue;
            }

            let proj_id = ids::project_id(&rel_dir);
            if seen_project_ids.contains(&proj_id) {
                continue;
            }
            let role = NodeKind::Library;
            let workload_id = workload_id_for_project(role, &rel_dir, folder_name);
            let manifest_path = format!("{rel_dir}/package.json");
            if register_project(
                DiscoveredProject {
                    id: proj_id.clone(),
                    workload_id,
                    name: folder_name.to_owned(),
                    package_name: raw_pkg_name.map(str::to_owned),
                    rel_dir: rel_dir.clone(),
                    manifest_path,
                    project_type: "typescript".to_owned(),
                    language: "typescript".to_owned(),
                    role,
                },
                result,
                seen_project_ids,
                seen_workload_ids,
            ) {
                if let Some(pn) = raw_pkg_name {
                    produced_pkg_names.push((pn.to_ascii_lowercase(), proj_id.clone()));
                }
                emit_package_json_hooks(&val, &rel_dir, &proj_id, result);
                produced_pkg_names.push((folder_name.to_ascii_lowercase(), proj_id));
            }
        }
    }
}

/// Links nested sub-projects inside an enclosing compatible parent project (`CONTAINS`, plus
/// `DEPENDS_ON` from non-C# non-library parent to nested library, matching C# `LinkNestedSubProjects`).
pub(super) fn link_nested_subprojects(
    projects: &[DiscoveredProject],
    edges: &mut Vec<ExtractedEdge>,
    seen_proj_dep_pairs: &mut FxHashSet<(usize, usize)>,
) {
    fn norm_eco(s: &str) -> &str {
        match s {
            "typescript" | "javascript" | "cloudflare-worker" | "cloudflare-pages" => "js",
            "kotlin" | "java" => "jvm",
            "fsharp" | "vbnet" | "csharp" => "dotnet",
            other => other,
        }
    }
    let are_compatible = |a: &str, b: &str| norm_eco(a) == norm_eco(b);

    for (child_idx, child) in projects.iter().enumerate() {
        let child_path = child.rel_dir.trim_matches('/');
        if child_path.is_empty() || child_path.starts_with("../") {
            continue;
        }
        let mut best_parent_idx: Option<usize> = None;
        let mut best_parent_len: isize = -1;

        for (cand_idx, cand) in projects.iter().enumerate() {
            if cand_idx == child_idx || !are_compatible(&cand.language, &child.language) {
                continue;
            }
            let parent_path = cand.rel_dir.trim_matches('/');
            if parent_path.starts_with("../") {
                continue;
            }
            if parent_path.is_empty() {
                if cand.project_type == "script" {
                    continue;
                }
                if best_parent_len < 0 {
                    best_parent_idx = Some(cand_idx);
                    best_parent_len = 0;
                }
                continue;
            }
            if child_path.len() > parent_path.len()
                && child_path.as_bytes().get(parent_path.len()) == Some(&b'/')
                && child_path[..parent_path.len()].eq_ignore_ascii_case(parent_path)
                && (parent_path.len() as isize) > best_parent_len
            {
                best_parent_idx = Some(cand_idx);
                best_parent_len = parent_path.len() as isize;
            }
        }

        if let Some(parent_idx) = best_parent_idx {
            let parent = &projects[parent_idx];
            edges.push(ExtractedEdge::new(
                &parent.id,
                &child.id,
                RelationshipKind::Contains,
            ));
            let child_is_lib = matches!(child.role, NodeKind::Library | NodeKind::SharedLibrary);
            let parent_is_lib = matches!(parent.role, NodeKind::Library | NodeKind::SharedLibrary);
            if child_is_lib
                && !parent_is_lib
                && parent.language != "csharp"
                && seen_proj_dep_pairs.insert((parent_idx, child_idx))
            {
                edges.push(
                    ExtractedEdge::new(&parent.id, &child.id, RelationshipKind::DependsOn)
                        .with_prop("category", "library")
                        .with_prop("dependency_type", "library"),
                );
                if parent.workload_id != child.workload_id {
                    edges.push(ExtractedEdge::new(
                        &parent.workload_id,
                        &child.workload_id,
                        RelationshipKind::DependsOn,
                    ));
                }
            }
        }
    }
}

