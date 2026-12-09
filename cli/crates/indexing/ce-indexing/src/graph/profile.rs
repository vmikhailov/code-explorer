//! `ScanProfile` projection policy applied during Phase 6 compaction.
//!
//! Controls only *which* fine-grained Layer 3 AST nodes survive into SQLite `graph.db`;
//! never modifies or renames properties inside `NodeData`.

use ce_ontology::{GraphNode, NodeKind};

use crate::options::ScanProfile;

/// Returns `true` if `node` should be persisted under `profile`.
#[inline]
pub fn should_persist_node(node: &GraphNode, profile: ScanProfile) -> bool {
    match profile {
        ScanProfile::Full => true,
        ScanProfile::Arch => !matches!(
            node.kind(),
            NodeKind::Scope | NodeKind::CallLiteral | NodeKind::CallArgument
        ),
    }
}
