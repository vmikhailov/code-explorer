//! Workspace skeleton materialization (`Workspace`, structural containers, `ProjectSyntax`,
//! folder chains, and `GitSettings` repository nodes).

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::path::{Path, PathBuf};

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{ExtractedEdge, ExtractedNode};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::projects::{DiscoveredProject, ProjectIndex};

use super::filters::{
    GitMetadata, detect_git_metadata, ensure_folder_chain, folder_id_for_rel,
    is_excluded_docker_file_node, normalize_root_for_id,
};

pub(super) struct SkeletonIds {
    pub(super) files_struct_id: String,
    pub(super) seen_folders: FxHashSet<String>,
}

const FILES_STRUCTURE_LABEL: &str = "FilesStructure";
const PROJECTS_STRUCTURE_LABEL: &str = "ProjectsStructure";
const SYNTAX_STRUCTURE_LABEL: &str = "SyntaxStructure";
const SEMANTIC_STRUCTURE_LABEL: &str = "SemanticStructure";
const PROJECT_SYNTAX_LABEL: &str = "ProjectSyntax";
const GIT_SETTINGS_LABEL: &str = "Git Settings";

#[allow(clippy::too_many_arguments)]
pub(super) fn materialize_workspace_skeleton(
    root: &Path,
    ws_id: &str,
    ws_name: &str,
    ws_path_str: &str,
    git_repo_dirs: &[String],
    project_index: &ProjectIndex,
    proj_nodes: &mut Vec<ExtractedNode>,
    proj_edges: &mut Vec<ExtractedEdge>,
    all_nodes: &mut Vec<ExtractedNode>,
    all_edges: &mut Vec<ExtractedEdge>,
) -> SkeletonIds {
    let files_struct_id = format!("{ws_id}:fs");
    let projects_struct_id = format!("{ws_id}:ps");
    let syntax_struct_id = format!("{ws_id}:ss");
    let semantic_struct_id = format!("{ws_id}:sem");

    let mut ws_node = ExtractedNode::new(ws_id, NodeKind::Workspace, ws_name).with_path(ws_path_str);
    if let Some(root_proj) = proj_nodes
        .iter()
        .find(|n| n.kind == NodeKind::Project && n.path.as_deref().unwrap_or("").is_empty())
    {
        if let Some(pkg) = root_proj.prop("package_name").and_then(|v| v.as_str())
            && !pkg.is_empty()
        {
            ws_node.set_prop("package_name", pkg);
        }
        if let Some(ver) = root_proj.prop("package_version").and_then(|v| v.as_str())
            && !ver.is_empty()
        {
            ws_node.set_prop("package_version", ver);
        }
    }
    all_nodes.push(ws_node);
    for (id, kind, label) in [
        (&files_struct_id, NodeKind::FilesStructure, FILES_STRUCTURE_LABEL),
        (&projects_struct_id, NodeKind::ProjectsStructure, PROJECTS_STRUCTURE_LABEL),
        (&syntax_struct_id, NodeKind::SyntaxStructure, SYNTAX_STRUCTURE_LABEL),
        (&semantic_struct_id, NodeKind::SemanticStructure, SEMANTIC_STRUCTURE_LABEL),
    ] {
        all_nodes.push(ExtractedNode::new(id, kind, label).with_path(ws_path_str));
        all_edges.push(ExtractedEdge::new(ws_id, id, RelationshipKind::Contains));
    }

    let mut dropped_docker_file_ids: FxHashSet<String> = FxHashSet::default();
    proj_nodes.retain(|n| {
        if n.kind == NodeKind::File && is_excluded_docker_file_node(&n.name) {
            dropped_docker_file_ids.insert(n.id.clone());
            return false;
        }
        true
    });
    if !dropped_docker_file_ids.is_empty() {
        proj_edges.retain(|e| {
            !dropped_docker_file_ids.contains(&e.from_id)
                && !dropped_docker_file_ids.contains(&e.to_id)
        });
    }

    all_nodes.append(proj_nodes);
    all_edges.append(proj_edges);

    let mut seen_folders: FxHashSet<String> = FxHashSet::default();
    let mut git_repo_cache: FxHashMap<PathBuf, Option<GitMetadata>> = FxHashMap::default();
    let root_git_meta = detect_git_metadata(root, &mut git_repo_cache);

    let ordered_projs = order_projects_topologically(project_index.projects(), all_edges);
    for proj in ordered_projs {
        all_edges.push(ExtractedEdge::new(
            &projects_struct_id,
            &proj.id,
            RelationshipKind::Contains,
        ));

        let proj_syntax_id = if proj.id.ends_with(':') {
            format!("{}syntax", proj.id)
        } else {
            format!("{}:syntax", proj.id)
        };
        all_nodes.push(
            ExtractedNode::new(&proj_syntax_id, NodeKind::ProjectSyntax, PROJECT_SYNTAX_LABEL)
                .with_path(&proj.rel_dir),
        );
        all_edges.push(ExtractedEdge::new(
            &syntax_struct_id,
            &proj_syntax_id,
            RelationshipKind::Contains,
        ));
        all_edges.push(ExtractedEdge::new(
            &proj_syntax_id,
            &proj.id,
            RelationshipKind::BelongsTo,
        ));

        let root_norm = normalize_root_for_id(root);
        if !proj.rel_dir.is_empty() {
            if proj.rel_dir != ".." && !proj.rel_dir.starts_with("../") {
                ensure_folder_chain(
                    &root_norm,
                    &proj.rel_dir,
                    &mut seen_folders,
                    all_nodes,
                    all_edges,
                );
                let folder_id = folder_id_for_rel(&root_norm, &proj.rel_dir);
                all_edges.push(ExtractedEdge::new(
                    &proj.id,
                    &folder_id,
                    RelationshipKind::LocatedIn,
                ));
            }
        } else {
            all_edges.push(ExtractedEdge::new(
                &proj.id,
                ws_id,
                RelationshipKind::LocatedIn,
            ));
        }
    }

    materialize_git_settings_nodes(
        root,
        ws_id,
        &files_struct_id,
        git_repo_dirs,
        project_index,
        root_git_meta,
        &mut git_repo_cache,
        &mut seen_folders,
        all_nodes,
        all_edges,
    );

    SkeletonIds {
        files_struct_id,
        seen_folders,
    }
}

const SHARED_LIB_HINTS: &[&str] = &[
    "shared",
    "common",
    "core",
    "utils",
    "sdk",
    "types",
    "models",
    "contracts",
    "config",
    "-ui",
    "/ui",
];

fn has_shared_lib_hint(val: &str) -> bool {
    let low = val.to_ascii_lowercase();
    SHARED_LIB_HINTS.iter().any(|h| low.contains(h))
}

fn project_topological_tier(p: &DiscoveredProject) -> u8 {
    if p.role == NodeKind::TestSuite {
        2
    } else if matches!(p.role, NodeKind::Library | NodeKind::SharedLibrary)
        || has_shared_lib_hint(&p.name)
        || has_shared_lib_hint(&p.rel_dir)
    {
        0
    } else {
        1
    }
}

/// Ports C# `Layer3SyntacticAnalyzer.OrderProjectsTopologically`: orders projects by
/// `(tier, -dependents_count, original_index)` once all `DependsOn` prerequisites are ready.
fn order_projects_topologically<'a>(
    projects: &'a [DiscoveredProject],
    edges: &[ExtractedEdge],
) -> Vec<&'a DiscoveredProject> {
    if projects.len() <= 1 {
        return projects.iter().collect();
    }
    let n = projects.len();
    let mut idx_by_id: FxHashMap<&str, usize> = FxHashMap::default();
    for (i, p) in projects.iter().enumerate() {
        idx_by_id.insert(p.id.as_str(), i);
    }
    let mut dependents: Vec<FxHashSet<usize>> = vec![FxHashSet::default(); n];
    let mut in_degree: Vec<usize> = vec![0; n];

    for e in edges {
        if e.kind != RelationshipKind::DependsOn {
            continue;
        }
        let (Some(&from_idx), Some(&to_idx)) = (
            idx_by_id.get(e.from_id.as_str()),
            idx_by_id.get(e.to_id.as_str()),
        ) else {
            continue;
        };
        if from_idx != to_idx && dependents[to_idx].insert(from_idx) {
            in_degree[from_idx] += 1;
        }
    }

    let mut heap: BinaryHeap<Reverse<(u8, isize, usize)>> = BinaryHeap::new();
    for (i, p) in projects.iter().enumerate() {
        if in_degree[i] == 0 {
            heap.push(Reverse((
                project_topological_tier(p),
                -(dependents[i].len() as isize),
                i,
            )));
        }
    }

    let mut visited = vec![false; n];
    let mut out: Vec<&'a DiscoveredProject> = Vec::with_capacity(n);
    while let Some(Reverse((_, _, ready_idx))) = heap.pop() {
        if visited[ready_idx] {
            continue;
        }
        visited[ready_idx] = true;
        out.push(&projects[ready_idx]);
        let mut consumers: Vec<usize> = dependents[ready_idx].iter().copied().collect();
        consumers.sort_unstable();
        for c_idx in consumers {
            in_degree[c_idx] -= 1;
            if in_degree[c_idx] == 0 && !visited[c_idx] {
                heap.push(Reverse((
                    project_topological_tier(&projects[c_idx]),
                    -(dependents[c_idx].len() as isize),
                    c_idx,
                )));
            }
        }
    }

    if out.len() < n {
        let mut rem: Vec<usize> = (0..n).filter(|&i| !visited[i]).collect();
        rem.sort_by_key(|&i| {
            (
                project_topological_tier(&projects[i]),
                -(dependents[i].len() as isize),
                i,
            )
        });
        for i in rem {
            out.push(&projects[i]);
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn materialize_git_settings_nodes(
    root: &Path,
    ws_id: &str,
    files_struct_id: &str,
    git_repo_dirs: &[String],
    project_index: &ProjectIndex,
    root_git_meta: Option<GitMetadata>,
    git_repo_cache: &mut FxHashMap<PathBuf, Option<GitMetadata>>,
    seen_folders: &mut FxHashSet<String>,
    all_nodes: &mut Vec<ExtractedNode>,
    all_edges: &mut Vec<ExtractedEdge>,
) {
    let mut seen_git_ids: FxHashSet<String> = FxHashSet::default();
    let mut git_dir_to_id: Vec<(String, String)> = Vec::new();
    for git_dir in git_repo_dirs {
        let git_id = if git_dir.is_empty() {
            format!("{ws_id}:git")
        } else {
            format!("{ws_id}:git:{git_dir}")
        };
        if !seen_git_ids.insert(git_id.clone()) {
            continue;
        }
        let repo_abs = if git_dir.is_empty() {
            root.to_path_buf()
        } else {
            root.join(git_dir)
        };
        let meta = detect_git_metadata(&repo_abs, git_repo_cache)
            .or_else(|| root_git_meta.clone())
            .unwrap_or_default();
        let git_name = if git_dir.is_empty() {
            GIT_SETTINGS_LABEL.to_owned()
        } else {
            let base = git_dir.rsplit('/').next().unwrap_or(git_dir);
            format!("{GIT_SETTINGS_LABEL} ({base})")
        };
        let repo_name = if git_dir.is_empty() {
            root.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            git_dir.rsplit('/').next().unwrap_or(git_dir).to_owned()
        };
        let mut git_node = ExtractedNode::new(&git_id, NodeKind::GitSettings, git_name)
            .with_path(git_dir.as_str());
        git_node.set_prop(
            "branch",
            meta.branch.clone().unwrap_or_else(|| "Unknown".to_owned()),
        );
        if let Some(ref origin) = meta.origin_url {
            git_node.set_prop("origin_url", origin.clone());
        }
        if let Some(ref user_name) = meta.user_name {
            git_node.set_prop("user_name", user_name.clone());
        }
        if let Some(ref user_email) = meta.user_email {
            git_node.set_prop("user_email", user_email.clone());
        }
        if let Some(ref commit_hash) = meta.commit_hash {
            git_node.set_prop("commit_hash", commit_hash.clone());
            git_node.set_prop("head_commit", commit_hash.clone());
        }
        if !repo_name.is_empty() {
            git_node.set_prop("repo_name", repo_name);
        }
        all_nodes.push(git_node);
        all_edges.push(ExtractedEdge::new(
            files_struct_id,
            &git_id,
            RelationshipKind::Contains,
        ));

        let root_norm = normalize_root_for_id(root);
        if !git_dir.is_empty() {
            ensure_folder_chain(&root_norm, git_dir, seen_folders, all_nodes, all_edges);
        }
        git_dir_to_id.push((git_dir.clone(), git_id));
    }

    git_dir_to_id.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
    let ordered_projs = order_projects_topologically(project_index.projects(), all_edges);
    for proj in ordered_projs {
        let proj_dir_lower = proj.rel_dir.to_ascii_lowercase();
        let matched = git_dir_to_id.iter().find(|(gd, _)| {
            if gd.is_empty() {
                true
            } else {
                let gd_lower = gd.to_ascii_lowercase();
                proj_dir_lower == gd_lower
                    || (proj_dir_lower.starts_with(&gd_lower)
                        && proj_dir_lower.as_bytes().get(gd_lower.len()) == Some(&b'/'))
            }
        });
        if let Some((_, git_id)) = matched {
            all_edges.push(ExtractedEdge::new(
                &proj.id,
                git_id,
                RelationshipKind::UsesGit,
            ));
        }
    }
}
