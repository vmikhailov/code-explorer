//! Workspace skeleton materialization (`Workspace`, structural containers, `ProjectSyntax`,
//! folder chains, and `GitSettings` repository nodes).

use std::path::{Path, PathBuf};

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{ExtractedEdge, ExtractedNode, ids};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::projects::ProjectIndex;

use super::filters::{
    GitMetadata, detect_git_metadata, ensure_folder_chain, is_excluded_docker_file_node,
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

    all_nodes.push(ExtractedNode::new(ws_id, NodeKind::Workspace, ws_name).with_path(ws_path_str));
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

    for proj in project_index.projects() {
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

        if !proj.rel_dir.is_empty() {
            ensure_folder_chain(&proj.rel_dir, &mut seen_folders, all_nodes, all_edges);
            let folder_id = ids::folder_id(&proj.rel_dir);
            all_edges.push(ExtractedEdge::new(
                &proj.id,
                &folder_id,
                RelationshipKind::LocatedIn,
            ));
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
        let mut git_node = ExtractedNode::new(&git_id, NodeKind::GitSettings, git_name)
            .with_path(git_dir.as_str());
        if let Some(ref branch) = meta.branch {
            git_node.set_prop("branch", branch.clone());
        }
        if let Some(ref origin) = meta.origin_url {
            git_node.set_prop("origin_url", origin.clone());
        }
        all_nodes.push(git_node);
        all_edges.push(ExtractedEdge::new(
            files_struct_id,
            &git_id,
            RelationshipKind::Contains,
        ));

        if !git_dir.is_empty() {
            ensure_folder_chain(git_dir, seen_folders, all_nodes, all_edges);
        }
        git_dir_to_id.push((git_dir.clone(), git_id));
    }

    git_dir_to_id.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
    for proj in project_index.projects() {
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
