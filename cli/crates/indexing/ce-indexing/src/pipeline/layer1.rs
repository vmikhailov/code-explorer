//! Phase 1 (Layer 1): Physical filesystem topology (`Workspace`, `FilesStructure`, `Folder`, `File`).

use ce_ontology::{
    EdgeData, FileProps, FolderProps, GraphNode, NodeData, RelationshipKind, WorkspaceProps,
};

use crate::discovery::{parent_rel_dir, DiscoveryResult};
use crate::graph::{NodeIdx, WorkGraph};
use crate::ids;
use crate::options::IndexOptions;
use crate::progress::{ProgressPhase, ProgressTracker};

/// Layer 1 root node handles needed by subsequent layers.
#[derive(Debug, Clone, Copy)]
pub struct Layer1Roots {
    pub workspace: NodeIdx,
    pub files_struct: NodeIdx,
}

/// Populates Layer 1 physical nodes and `CONTAINS` hierarchy into `graph`.
pub fn build_layer1_topology(
    options: &IndexOptions,
    discovery: &DiscoveryResult,
    graph: &mut WorkGraph,
    tracker: &ProgressTracker,
) -> Layer1Roots {
    let root_norm = options
        .workspace_root
        .to_string_lossy()
        .replace('\\', "/");
    let root_trimmed = root_norm.trim_end_matches('/');
    let ws_name = options
        .workspace_root
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("workspace");

    let (workspace, _) = graph.add_node_or_get(
        GraphNode::new(
            ids::WORKSPACE_ID,
            ws_name,
            NodeData::Workspace(WorkspaceProps {
                root_path: root_trimmed.to_owned(),
                repository_url: None,
            }),
        )
        .with_path(""),
    );

    let (files_struct, _) = graph.add_node_or_get(GraphNode::new(
        ids::FILES_STRUCT_ID,
        "Files",
        NodeData::FilesStructure,
    ));
    graph.add_edge(
        workspace,
        files_struct,
        RelationshipKind::Contains,
        EdgeData::None,
    );

    let total_items = discovery.folders.len() + discovery.files.len();
    let mut processed_items = 0usize;

    // Folders are sorted lexicographically so parents precede children.
    for rel_dir in &discovery.folders {
        let name = rel_dir.rsplit('/').next().unwrap_or(rel_dir);
        let depth = rel_dir.matches('/').count().saturating_add(1).min(u16::MAX as usize) as u16;
        let (fidx, _) = graph.add_node_or_get(
            GraphNode::new(
                ids::folder_id(rel_dir),
                name,
                NodeData::Folder(FolderProps { depth }),
            )
            .with_path(rel_dir.clone()),
        );
        let parent_dir = parent_rel_dir(rel_dir);
        let parent_idx = if parent_dir.is_empty() {
            files_struct
        } else {
            graph
                .get_by_id(&ids::folder_id(&parent_dir))
                .unwrap_or(files_struct)
        };
        graph.add_edge(parent_idx, fidx, RelationshipKind::Contains, EdgeData::None);
        processed_items += 1;
        if total_items > 0 && (processed_items & 0x1FF) == 0 {
            let frac = processed_items as f32 / total_items as f32;
            tracker.report_subprogress(
                ProgressPhase::Layer1,
                frac,
                None,
                processed_items,
                total_items,
                || {
                    format!(
                        "Building physical topology ({processed_items}/{total_items} entries)..."
                    )
                },
            );
        }
    }

    // Materialize root and nested `.git` repositories (`GitSettings`).
    for (rel_dir, git_props) in &discovery.git_repos {
        let (git_id, parent_idx) = if rel_dir.is_empty() {
            (ids::GIT_SETTINGS_ID.to_owned(), files_struct)
        } else {
            let pid = graph
                .get_by_id(&ids::folder_id(rel_dir))
                .unwrap_or(files_struct);
            (format!("{}:{rel_dir}", ids::GIT_SETTINGS_ID), pid)
        };
        let mut gnode = GraphNode::new(git_id, "Git Settings", NodeData::GitSettings(git_props.clone()));
        if !rel_dir.is_empty() {
            gnode = gnode.with_path(rel_dir.clone());
        }
        let (git_idx, _) = graph.add_node_or_get(gnode);
        graph.add_edge(parent_idx, git_idx, RelationshipKind::Contains, EdgeData::None);
    }

    for df in &discovery.files {
        let full_path = if root_trimmed.is_empty() {
            df.rel_path.clone()
        } else {
            format!("{root_trimmed}/{}", df.rel_path)
        };
        let (file_idx, _) = graph.add_node_or_get(
            GraphNode::new(
                ids::file_id(&df.rel_path),
                df.file_name.clone(),
                NodeData::File(FileProps {
                    full_path,
                    language: None,
                    artifact_role: df.artifact_role,
                    extension: df.extension.clone(),
                    size_bytes: df.size_bytes,
                    loc: 0,
                    is_test: ce_parser_sdk::is_test_file_path(&df.rel_path),
                    is_generated: false,
                    namespace: None,
                    project_name: None,
                    directive: None,
                }),
            )
            .with_path(df.rel_path.clone())
            .with_file_path(df.rel_path.clone()),
        );
        let parent_idx = if df.rel_dir.is_empty() {
            files_struct
        } else {
            graph
                .get_by_id(&ids::folder_id(&df.rel_dir))
                .unwrap_or(files_struct)
        };
        graph.add_edge(parent_idx, file_idx, RelationshipKind::Contains, EdgeData::None);
        processed_items += 1;
        if total_items > 0 && (processed_items & 0x1FF) == 0 {
            let frac = processed_items as f32 / total_items as f32;
            tracker.report_subprogress(
                ProgressPhase::Layer1,
                frac,
                None,
                processed_items,
                total_items,
                || {
                    format!(
                        "Building physical topology ({processed_items}/{total_items} entries)..."
                    )
                },
            );
        }
    }

    Layer1Roots {
        workspace,
        files_struct,
    }
}
