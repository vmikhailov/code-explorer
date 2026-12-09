//! `ScanProfile` projection policy applied during Phase 6 compaction.
//!
//! Controls only *which* fine-grained Layer 3 AST nodes survive into SQLite `graph.db`;
//! never modifies or renames properties inside `NodeData`.

use ce_ontology::{CallLiteralRole, GraphNode, NodeData, NodeKind};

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
        ScanProfile::Compact => match &node.data {
            NodeData::CallLiteral(props) => {
                if props.is_test {
                    return false;
                }
                if matches!(props.role, CallLiteralRole::Formatting | CallLiteralRole::Assertion) {
                    return false;
                }
                let trimmed = props.value.trim();
                !trimmed.is_empty() && trimmed.chars().any(char::is_alphanumeric)
            }
            _ => true,
        },
    }
}
