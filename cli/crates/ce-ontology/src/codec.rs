use crate::{
    NodeKind, OntologyError, RelationshipKind, MODULE_CONCRETE_KINDS, WORKLOAD_CONCRETE_KINDS,
};

/// Role kinds corresponding to project-level nodes (`GraphKindCodec.ProjectRoleKindIdsSql`).
pub const PROJECT_ROLE_KINDS: &[NodeKind] = &[
    NodeKind::Service,
    NodeKind::App,
    NodeKind::Library,
    NodeKind::SharedLibrary,
    NodeKind::Worker,
    NodeKind::CliTool,
    NodeKind::Test,
    NodeKind::TestSuite,
];

/// Role kinds for non-workload module nodes (`GraphKindCodec.ModuleOnlyRoleKindIdsSql`).
pub const MODULE_ONLY_ROLE_KINDS: &[NodeKind] = &[
    NodeKind::Library,
    NodeKind::SharedLibrary,
    NodeKind::Test,
    NodeKind::TestSuite,
];

/// Project and workload kinds (`GraphKindCodec.ProjectAndWorkloadKindsSql`).
pub const PROJECT_AND_WORKLOAD_KINDS: &[NodeKind] = &[
    NodeKind::Project,
    NodeKind::Service,
    NodeKind::App,
    NodeKind::Worker,
    NodeKind::Library,
    NodeKind::CliTool,
];

/// Primary code symbol kinds (`GraphKindCodec.SymbolKindsSql`).
pub const SYMBOL_KINDS: &[NodeKind] = &[NodeKind::Type, NodeKind::Function, NodeKind::Endpoint];

/// External/storage sink kinds (`GraphKindCodec.SinkKindsSql`).
pub const SINK_KINDS: &[NodeKind] = &[
    NodeKind::ExternalService,
    NodeKind::Database,
    NodeKind::Query,
    NodeKind::CloudService,
];

/// Architectural node kinds (`GraphKindCodec.ArchitecturalNodeKindsSql`).
pub const ARCHITECTURAL_NODE_KINDS: &[NodeKind] = &[
    NodeKind::Endpoint,
    NodeKind::Table,
    NodeKind::Topic,
    NodeKind::Type,
];

/// File and symbol kinds (`GraphKindCodec.FileAndSymbolKindsSql`).
pub const FILE_AND_SYMBOL_KINDS: &[NodeKind] = &[
    NodeKind::File,
    NodeKind::Folder,
    NodeKind::Type,
    NodeKind::Function,
    NodeKind::Endpoint,
    NodeKind::EntryPoint,
];

/// Symbol kinds tracked for diff/impact analysis (`GraphKindCodec.ChangedSymbolKindsSql`).
pub const CHANGED_SYMBOL_KINDS: &[NodeKind] =
    &[NodeKind::Function, NodeKind::Type, NodeKind::Member];

/// Database usage relationship kinds (`GraphKindCodec.DatabaseUsageRelsSql`).
pub const DATABASE_USAGE_RELS: &[RelationshipKind] = &[
    RelationshipKind::UsesDb,
    RelationshipKind::ReadsFrom,
    RelationshipKind::WritesTo,
];

/// Encodes a `NodeKind` to its `graph.db` v7 integer ID.
#[inline]
pub const fn encode_node_kind(kind: NodeKind) -> i32 {
    kind.id()
}

/// Encodes a `NodeKind` label string (case-insensitive / alias) to its integer ID.
pub fn encode_node_kind_label(label: &str) -> Result<i32, OntologyError> {
    if label.trim().is_empty() {
        return Ok(NodeKind::Unspecified.id());
    }
    match NodeKind::from_label(label) {
        Some(kind) if kind != NodeKind::Unspecified => Ok(kind.id()),
        _ => Err(OntologyError::UnknownNodeKind(label.to_owned())),
    }
}

/// Decodes a `graph.db` v7 integer node kind ID to its canonical Cypher label.
/// Returns `None` for `0` (`Unspecified`) or unknown IDs.
#[inline]
pub const fn decode_node_kind(id: i32) -> Option<&'static str> {
    if id <= 0 {
        return None;
    }
    match NodeKind::from_id(id) {
        Some(kind) => Some(kind.label()),
        None => None,
    }
}

/// Encodes a `RelationshipKind` to its `graph.db` v7 integer ID.
#[inline]
pub const fn encode_rel_kind(kind: RelationshipKind) -> i32 {
    kind.id()
}

/// Encodes a `RelationshipKind` label string (case-insensitive / alias) to its integer ID.
pub fn encode_rel_kind_label(label: &str) -> Result<i32, OntologyError> {
    if label.trim().is_empty() {
        return Ok(RelationshipKind::Unspecified.id());
    }
    match RelationshipKind::from_label(label) {
        Some(kind) if kind != RelationshipKind::Unspecified => Ok(kind.id()),
        _ => Err(OntologyError::UnknownRelationshipKind(label.to_owned())),
    }
}

/// Decodes a `graph.db` v7 integer relationship kind ID to its canonical Cypher type.
/// Returns `None` for `0` (`Unspecified`) or unknown IDs.
#[inline]
pub const fn decode_rel_kind(id: i32) -> Option<&'static str> {
    if id <= 0 {
        return None;
    }
    match RelationshipKind::from_id(id) {
        Some(kind) => Some(kind.label()),
        None => None,
    }
}

/// Returns `true` if `kind` is an abstract ontology label (`Module` or `Workload`).
#[inline]
pub const fn is_abstract_node_kind(kind: NodeKind) -> bool {
    kind.is_abstract()
}

/// Expands abstract `NodeKind`s (`Workload`, `Module`) to concrete kinds.
#[inline]
pub const fn expand_concrete_node_kinds(kind: NodeKind) -> &'static [NodeKind] {
    match kind {
        NodeKind::Workload => WORKLOAD_CONCRETE_KINDS,
        NodeKind::Module => MODULE_CONCRETE_KINDS,
        _ => kind.expand_concrete(),
    }
}

/// Appends a non-negative `i32` in base 10 directly into `out` without `core::fmt`.
#[inline]
pub(crate) fn push_i32(out: &mut String, mut val: i32) {
    if val == 0 {
        out.push('0');
        return;
    }
    let mut digits = [0u8; 11];
    let mut i = digits.len();
    let neg = val < 0;
    if neg {
        out.push('-');
    }
    while val != 0 {
        i -= 1;
        let rem = (val % 10).unsigned_abs() as u8;
        digits[i] = b'0' + rem;
        val /= 10;
    }
    // SAFETY: `digits[i..]` contains only ASCII '0'..='9'.
    for &b in &digits[i..] {
        out.push(b as char);
    }
}

/// Formats a slice of `NodeKind`s as a comma-separated integer ID list for SQL `IN (...)`.
pub fn node_kinds_in_sql(kinds: &[NodeKind]) -> String {
    if kinds.is_empty() {
        return String::from("0");
    }
    let mut out = String::with_capacity(kinds.len() * 4);
    for (idx, &k) in kinds.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        push_i32(&mut out, k.id());
    }
    out
}

/// Formats a slice of `RelationshipKind`s as a comma-separated integer ID list for SQL `IN (...)`.
pub fn rel_kinds_in_sql(kinds: &[RelationshipKind]) -> String {
    if kinds.is_empty() {
        return String::from("0");
    }
    let mut out = String::with_capacity(kinds.len() * 4);
    for (idx, &k) in kinds.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        push_i32(&mut out, k.id());
    }
    out
}

/// Builds a SQL predicate for a single node label (expanding abstract kinds like `Module` / `Workload`).
///
/// Example: `build_single_label_filter_sql("n.kind", "Function")` -> `"n.kind = 15"`.
/// Example: `build_single_label_filter_sql("n.kind", "Workload")` -> `"n.kind IN (1, 2, 3, 4)"`.
pub fn build_single_label_filter_sql(
    kind_col_sql: &str,
    label: &str,
) -> Result<String, OntologyError> {
    let kind = match NodeKind::from_label(label) {
        Some(k) if k != NodeKind::Unspecified => k,
        _ => return Err(OntologyError::UnknownNodeKind(label.to_owned())),
    };
    Ok(build_kind_predicate_sql(kind_col_sql, kind))
}

/// Builds a SQL predicate for a single known `NodeKind` (expanding abstract kinds).
#[inline]
pub fn build_kind_predicate_sql(kind_col_sql: &str, kind: NodeKind) -> String {
    let expanded = expand_concrete_node_kinds(kind);
    if expanded.len() == 1 {
        let mut out = String::with_capacity(kind_col_sql.len() + 6);
        out.push_str(kind_col_sql);
        out.push_str(" = ");
        push_i32(&mut out, expanded[0].id());
        out
    } else {
        let mut out = String::with_capacity(kind_col_sql.len() + 6 + expanded.len() * 4);
        out.push_str(kind_col_sql);
        out.push_str(" IN (");
        for (idx, &k) in expanded.iter().enumerate() {
            if idx > 0 {
                out.push_str(", ");
            }
            push_i32(&mut out, k.id());
        }
        out.push(')');
        out
    }
}

/// Builds a deduplicated SQL predicate for one or more node labels (expanding abstract kinds).
pub fn build_labels_filter_sql(
    kind_col_sql: &str,
    labels: &[&str],
) -> Result<String, OntologyError> {
    if labels.len() == 1 {
        return build_single_label_filter_sql(kind_col_sql, labels[0]);
    }

    let mut ids: Vec<i32> = Vec::with_capacity(labels.len() * 2);
    for &label in labels {
        let kind = match NodeKind::from_label(label) {
            Some(k) if k != NodeKind::Unspecified => k,
            _ => return Err(OntologyError::UnknownNodeKind(label.to_owned())),
        };
        for &concrete in expand_concrete_node_kinds(kind) {
            let id = concrete.id();
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }

    if ids.is_empty() {
        return Ok(String::from("1 = 0"));
    }
    if ids.len() == 1 {
        let mut out = String::with_capacity(kind_col_sql.len() + 6);
        out.push_str(kind_col_sql);
        out.push_str(" = ");
        push_i32(&mut out, ids[0]);
        return Ok(out);
    }

    let mut out = String::with_capacity(kind_col_sql.len() + 6 + ids.len() * 4);
    out.push_str(kind_col_sql);
    out.push_str(" IN (");
    for (idx, &id) in ids.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        push_i32(&mut out, id);
    }
    out.push(')');
    Ok(out)
}
