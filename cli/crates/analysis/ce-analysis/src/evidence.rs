//! Creation-time Evidence resolver shared by `ce-http-server`, `ce-cli` (`ce evidence`),
//! and `ce-server` (MCP `get_evidence`).
//!
//! Primary path reads creation-time provenance recorded by `ce-indexing` v2.2+:
//! - Rolled-up L5 edges (`evidence_ids`, `evidence_count`, `evidence_truncated`) resolved in
//!   bounded batched SQL queries (`confidence: "recorded"`).
//! - Symbol-level L4 edges (`file_path`, `line`, `line_end`, `operation`, `evidence_kind`)
//!   with exact call-site line priority over enclosing function `start_line`.
//!
//! When a database predates creation-time provenance (or an edge kind carries no rolled-up
//! `evidence_ids`), callers can fall back to structural containment lookup marked
//! `confidence: "inferred"`.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;

use ce_ontology::{
    decode_rel_kind, node_kinds_in_sql, rel_kinds_in_sql, NodeKind, RelationshipKind,
    RolledUpEvidenceProps, Urn, PROJECT_AND_WORKLOAD_KINDS,
};
use ce_storage::GraphStore;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::error::Result;
use crate::helpers::normalize_slashes;

/// Provenance confidence level matching the v1/v2 evidence protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceConfidence {
    Recorded,
    Inferred,
}

impl EvidenceConfidence {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Recorded => "recorded",
            Self::Inferred => "inferred",
        }
    }
}

/// Single concrete code or config evidence record backing an architectural node or edge.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceItem {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub operation: String,
    pub file_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_start: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_end: Option<i64>,
    pub confidence: EvidenceConfidence,
    pub caller_symbol: String,
    pub target_symbol: String,
    pub service_name: String,
    pub reason: String,
}

/// Response for edge provenance lookup (`A -> B`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeEvidenceReport {
    pub source_id: String,
    pub target_id: String,
    pub edge_kind: String,
    pub total_count: usize,
    pub evidence_count: u32,
    pub evidence_truncated: bool,
    pub confidence: EvidenceConfidence,
    pub items: Vec<EvidenceItem>,
    pub warnings: Vec<String>,
}

/// Response for node provenance lookup (L4 semantic resource or workload/project).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeEvidenceReport {
    pub node_id: String,
    pub node_kind: String,
    pub node_name: String,
    pub total_count: usize,
    pub confidence: EvidenceConfidence,
    pub items: Vec<EvidenceItem>,
    pub warnings: Vec<String>,
}

/// Response for database provenance lookup.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseEvidenceReport {
    pub database_id: String,
    pub database_name: String,
    pub engine: String,
    pub schema: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_id: Option<String>,
    pub total_count: usize,
    pub evidence_count: u32,
    pub evidence_truncated: bool,
    pub confidence: EvidenceConfidence,
    pub items: Vec<EvidenceItem>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
struct LoadedNode {
    nid: i64,
    id: String,
    kind: Option<NodeKind>,
    name: String,
    file_path: String,
    props: Map<String, Value>,
}

const UI_SHORT_PREFIXES: &[&str] = &["svc", "proj", "lib", "ext", "tbl", "ep", "pkg", "node"];

const RESOURCE_URN_SHORT_DOMAINS: &[&str] = &["top", "es", "ext"];

fn is_resource_urn_domain(domain: &str) -> bool {
    matches!(
        NodeKind::from_label(domain),
        Some(NodeKind::Topic | NodeKind::Database | NodeKind::ExternalService)
    ) || RESOURCE_URN_SHORT_DOMAINS
        .iter()
        .any(|d| domain.eq_ignore_ascii_case(d))
}

/// Strips ontology/UI prefixes (`service:`, `domain:`, `topic:`, `svc:`, `db:`, etc.)
/// and extracts clean names from workspace resource URNs (`ws:top:<broker>:<name>`).
pub fn strip_ui_prefix(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches(':');
    if let Some(urn) = Urn::try_parse(trimmed) {
        if matches!(urn.prefix, "ws" | "workspace")
            && let Some(path) = urn.path
        {
            let clean_path = path.trim_end_matches(':');
            if is_resource_urn_domain(urn.domain)
                && let Some((_, tail)) = clean_path.rsplit_once(':')
                && !tail.is_empty()
            {
                return tail.to_owned();
            }
            return clean_path.to_owned();
        }
        if urn.prefix.starts_with("urn:ce")
            && let Some(name) = urn.name
        {
            return name.trim_end_matches(':').to_owned();
        }
    }
    if let Some((pref, rest)) = trimmed.split_once(':')
        && (NodeKind::from_label(pref).is_some()
            || UI_SHORT_PREFIXES
                .iter()
                .any(|p| pref.eq_ignore_ascii_case(p)))
    {
        return rest.trim().trim_end_matches(':').to_owned();
    }
    trimmed.to_owned()
}

/// Primary creation-time edge evidence resolver.
///
/// Looks up direct edges between `sources` and `targets` (in the requested direction only)
/// and hydrates recorded `evidence_ids` via batched SQL queries.
/// Returns `Ok(Some(report))` when creation-time `evidence_ids` were recorded on the edge(s),
/// or `Ok(None)` when callers should fall back to structural/heuristic lookup.
pub fn resolve_recorded_edge_evidence(
    store: &GraphStore,
    sources: &[String],
    targets: &[String],
    edge_kind: Option<&str>,
    limit: usize,
) -> Result<Option<EdgeEvidenceReport>> {
    if sources.is_empty() || targets.is_empty() {
        return Ok(None);
    }
    let cap = limit.clamp(1, 500);
    let src_nids = resolve_entity_nids(store, sources, true)?;
    let tgt_nids = resolve_entity_nids(store, targets, true)?;
    if src_nids.is_empty() || tgt_nids.is_empty() {
        return Ok(None);
    }

    let kind_filter = edge_kind
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("UNSPECIFIED"))
        .and_then(RelationshipKind::from_label);

    let src_list = join_i64s(&src_nids);
    let tgt_list = join_i64s(&tgt_nids);
    let kind_clause = kind_filter
        .map(|k| format!(" AND e.kind = {}", k.id()))
        .unwrap_or_default();
    let rev_msg_clause = match kind_filter {
        None
        | Some(
            RelationshipKind::PublishesTo
            | RelationshipKind::PublishedBy
            | RelationshipKind::Publishes
            | RelationshipKind::Produces
            | RelationshipKind::SubscribesTo
            | RelationshipKind::SubscribedBy
            | RelationshipKind::Subscribes
            | RelationshipKind::Consumes,
        ) => format!(
            " OR (e.from_id IN ({tgt_list}) AND e.to_id IN ({src_list}) AND e.kind IN ({}, {}))",
            RelationshipKind::PublishedBy.id(),
            RelationshipKind::SubscribedBy.id(),
        ),
        _ => String::new(),
    };

    let sql = format!(
        "SELECT e.from_id, e.to_id, e.kind, json(e.properties), \
                coalesce(sf.name, sf.id), coalesce(st.name, st.id) \
         FROM edges e \
         JOIN nodes sf ON sf.nid = e.from_id \
         JOIN nodes st ON st.nid = e.to_id \
         WHERE ((e.from_id IN ({src_list}) AND e.to_id IN ({tgt_list}){kind_clause}){rev_msg_clause}) \
           AND e.properties IS NOT NULL \
           AND json_extract(e.properties, '$.evidence_ids') IS NOT NULL;"
    );

    let rows = store.execute_sql(&sql, &BTreeMap::new())?.rows;
    if rows.is_empty() {
        return Ok(None);
    }

    let mut ordered_identities: Vec<(String, String)> = Vec::new();
    let mut seen_ids: FxHashSet<String> = FxHashSet::default();
    let mut total_recorded_count: u32 = 0;
    let mut any_truncated = false;
    let mut resolved_rel_label: Option<String> = kind_filter.map(|k| k.label().to_owned());

    for row in &rows {
        let rel_id = row.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
        if resolved_rel_label.is_none() {
            resolved_rel_label = decode_rel_kind(rel_id).map(str::to_owned);
        }
        let props = parse_props_obj(row.get(3));
        let src_name = row.get(4).and_then(Value::as_str).unwrap_or("").to_owned();
        if let Some(arr) = props.get("evidence_ids").and_then(Value::as_array) {
            for val in arr {
                if let Some(ident) = val.as_str()
                    && seen_ids.insert(ident.to_owned())
                {
                    ordered_identities.push((ident.to_owned(), src_name.clone()));
                }
            }
        }
        if let Some(cnt) = extract_u32(&props, "evidence_count") {
            total_recorded_count = total_recorded_count.saturating_add(cnt);
        }
        if props
            .get("evidence_truncated")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            any_truncated = true;
        }
    }

    if ordered_identities.is_empty() {
        return Ok(None);
    }

    let effective_count = total_recorded_count.max(ordered_identities.len() as u32);
    let truncated = any_truncated || ordered_identities.len() > cap;
    let (items, warnings) = hydrate_contributing_edges(store, &ordered_identities, cap)?;
    if items.is_empty() {
        return Ok(None);
    }

    Ok(Some(EdgeEvidenceReport {
        source_id: sources.first().cloned().unwrap_or_default(),
        target_id: targets.first().cloned().unwrap_or_default(),
        edge_kind: resolved_rel_label
            .or_else(|| edge_kind.map(str::to_owned))
            .unwrap_or_else(|| "UNSPECIFIED".to_owned()),
        total_count: items.len(),
        evidence_count: effective_count,
        evidence_truncated: truncated,
        confidence: EvidenceConfidence::Recorded,
        items,
        warnings,
    }))
}

/// Full edge evidence lookup for CLI (`ce evidence edge`) and MCP (`get_evidence`).
///
/// Uses creation-time recorded `evidence_ids` first (`confidence: "recorded"`), then falls back
/// to direct symbol-level edges between resolved scopes (`confidence: "inferred"`).
pub fn get_edge_evidence(
    store: &GraphStore,
    sources: &[String],
    targets: &[String],
    edge_kind: Option<&str>,
    limit: usize,
) -> Result<EdgeEvidenceReport> {
    if let Some(recorded) =
        resolve_recorded_edge_evidence(store, sources, targets, edge_kind, limit)?
    {
        return Ok(recorded);
    }

    let cap = limit.clamp(1, 500);
    let src_id = sources.first().cloned().unwrap_or_default();
    let tgt_id = targets.first().cloned().unwrap_or_default();
    let kind_filter = edge_kind
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("UNSPECIFIED"))
        .and_then(RelationshipKind::from_label);

    let src_scope = expand_scope_member_nids(store, sources)?;
    let tgt_scope = expand_scope_member_nids(store, targets)?;
    if src_scope.is_empty() || tgt_scope.is_empty() {
        return Ok(EdgeEvidenceReport {
            source_id: src_id,
            target_id: tgt_id,
            edge_kind: edge_kind.unwrap_or("UNSPECIFIED").to_owned(),
            total_count: 0,
            evidence_count: 0,
            evidence_truncated: false,
            confidence: EvidenceConfidence::Inferred,
            items: Vec::new(),
            warnings: Vec::new(),
        });
    }

    let kind_clause = kind_filter
        .map(|k| format!(" AND e.kind = {}", k.id()))
        .unwrap_or_default();
    let a_fp = resolved_fp_sql("a");
    let b_fp = resolved_fp_sql("b");
    let sql = format!(
        "SELECT a.id, a.kind, coalesce(a.name, a.id), {a_fp}, json(a.properties), \
                e.kind, json(e.properties), \
                b.id, b.kind, coalesce(b.name, b.id), {b_fp}, json(b.properties) \
         FROM edges e \
         JOIN nodes a ON a.nid = e.from_id \
         JOIN nodes b ON b.nid = e.to_id \
         WHERE e.from_id IN ({}) AND e.to_id IN ({}){kind_clause} \
           AND a.nid != b.nid \
         LIMIT {cap};",
        join_i64s(&src_scope),
        join_i64s(&tgt_scope),
    );
    let rows = store.execute_sql(&sql, &BTreeMap::new())?.rows;
    let mut items = Vec::with_capacity(rows.len());
    let mut seen: HashSet<(String, String, String, String, Option<i64>)> = HashSet::new();
    for row in &rows {
        let aid = row.first().and_then(Value::as_str).unwrap_or("");
        let aname = row.get(2).and_then(Value::as_str).unwrap_or(aid);
        let afp = normalize_slashes(row.get(3).and_then(Value::as_str).unwrap_or("")).into_owned();
        let aprops = parse_props_obj(row.get(4));
        let rel_id = row.get(5).and_then(Value::as_i64).unwrap_or(0) as i32;
        let rel_enum = RelationshipKind::from_id(rel_id);
        let rel_str = decode_rel_kind(rel_id).unwrap_or("RELATED");
        let eprops = parse_props_obj(row.get(6));
        let bid = row.get(7).and_then(Value::as_str).unwrap_or("");
        let bkind = NodeKind::from_id(row.get(8).and_then(Value::as_i64).unwrap_or(0) as i32);
        let bname = row.get(9).and_then(Value::as_str).unwrap_or(bid);
        let bprops = parse_props_obj(row.get(11));

        let fp = eprops
            .get("file_path")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(|s| normalize_slashes(s).into_owned())
            .unwrap_or(afp);
        let (ls, le) = resolve_line_span(&eprops, &aprops, &fp);
        let op = resolve_operation(&eprops, &bprops, rel_enum, rel_str);
        let ev_kind = resolve_evidence_kind(&eprops, rel_enum, bkind);

        if !seen.insert((aid.to_owned(), op.clone(), bname.to_owned(), fp.clone(), ls)) {
            continue;
        }
        items.push(EvidenceItem {
            id: aid.to_owned(),
            kind: ev_kind,
            title: format!("{aname} -> {bname}"),
            operation: op,
            file_path: fp,
            line_start: ls,
            line_end: le,
            confidence: EvidenceConfidence::Inferred,
            caller_symbol: aname.to_owned(),
            target_symbol: bname.to_owned(),
            service_name: strip_ui_prefix(&src_id),
            reason: format!("Direct {rel_str} edge from '{aname}' to '{bname}'"),
        });
    }

    let total = items.len();
    Ok(EdgeEvidenceReport {
        source_id: src_id,
        target_id: tgt_id,
        edge_kind: edge_kind.unwrap_or("UNSPECIFIED").to_owned(),
        total_count: total,
        evidence_count: total as u32,
        evidence_truncated: false,
        confidence: EvidenceConfidence::Inferred,
        items,
        warnings: Vec::new(),
    })
}

/// Primary creation-time node evidence resolver for Layer 4 semantic resources
/// (`ExternalService`, `Table`, `Database`, `Topic`, `Endpoint`, `Job`, `Cache`,
/// `Transaction`, `Policy`, `Message`, `Procedure`).
///
/// Returns `Ok(Some(report))` for semantic L4/L5 resource nodes with recorded incoming
/// symbol-level edges (`SERVICE_CALL`, `CALLS_ENDPOINT`, `PUBLISHES_TO`, `SUBSCRIBES_TO`,
/// `READS_FROM`, `WRITES_TO`, `PERSISTED_IN`, `CONFIGURES`, `EXPOSED_BY`, `TRIGGERS`, etc.)
/// or discovery site provenance; returns `Ok(None)` for `Project`/workload nodes so callers
/// can apply workload-specific aggregation.
pub fn resolve_recorded_node_evidence(
    store: &GraphStore,
    ids: &[String],
    requested_kind: Option<&str>,
    limit: usize,
) -> Result<Option<NodeEvidenceReport>> {
    if ids.is_empty() {
        return Ok(None);
    }
    let cap = limit.clamp(1, 500);
    let semantic_resource_kinds = [
        NodeKind::ExternalService,
        NodeKind::Table,
        NodeKind::Database,
        NodeKind::Topic,
        NodeKind::Endpoint,
        NodeKind::EntryPoint,
        NodeKind::Job,
        NodeKind::Cache,
        NodeKind::Transaction,
        NodeKind::Policy,
        NodeKind::Message,
        NodeKind::Procedure,
    ];
    let matched = load_matching_nodes(store, ids, requested_kind)?;
    if matched.is_empty() {
        return Ok(None);
    }
    let only_semantic = matched
        .iter()
        .all(|n| n.kind.is_some_and(|k| semantic_resource_kinds.contains(&k)));
    if !only_semantic {
        return Ok(None);
    }

    let target_nids: Vec<i64> = matched.iter().map(|n| n.nid).collect();
    let rels_in = rel_kinds_in_sql(&[
        RelationshipKind::ServiceCall,
        RelationshipKind::CallsEndpoint,
        RelationshipKind::PublishesTo,
        RelationshipKind::Publishes,
        RelationshipKind::Produces,
        RelationshipKind::SubscribesTo,
        RelationshipKind::Subscribes,
        RelationshipKind::Consumes,
        RelationshipKind::Handles,
        RelationshipKind::ReadsFrom,
        RelationshipKind::WritesTo,
        RelationshipKind::QueriesDb,
        RelationshipKind::PersistedIn,
        RelationshipKind::Configures,
        RelationshipKind::UsesDb,
        RelationshipKind::ReadsCache,
        RelationshipKind::InvalidatesCache,
        RelationshipKind::ExecutesInTx,
        RelationshipKind::GuardedBy,
        RelationshipKind::Calls,
    ]);
    let rels_out = rel_kinds_in_sql(&[
        RelationshipKind::ExposedBy,
        RelationshipKind::Triggers,
        RelationshipKind::ImplementedBy,
    ]);
    let symbol_kinds = node_kinds_in_sql(&[
        NodeKind::Function,
        NodeKind::Type,
        NodeKind::Query,
        NodeKind::File,
        NodeKind::Endpoint,
    ]);
    let nid_list = join_i64s(&target_nids);

    let src_fp = resolved_fp_sql("src");
    let dst_fp = resolved_fp_sql("dst");
    let sql = format!(
        "SELECT src.id, src.kind, coalesce(src.name, src.id), {src_fp}, json(src.properties), \
                e.kind, json(e.properties), \
                tgt.id, tgt.kind, coalesce(tgt.name, tgt.id), json(tgt.properties) \
         FROM edges e \
         JOIN nodes src ON src.nid = e.from_id \
         JOIN nodes tgt ON tgt.nid = e.to_id \
         WHERE e.to_id IN ({nid_list}) AND e.kind IN ({rels_in}) AND src.kind IN ({symbol_kinds}) \
         UNION ALL \
         SELECT dst.id, dst.kind, coalesce(dst.name, dst.id), {dst_fp}, json(dst.properties), \
                e.kind, json(e.properties), \
                tgt.id, tgt.kind, coalesce(tgt.name, tgt.id), json(tgt.properties) \
         FROM edges e \
         JOIN nodes tgt ON tgt.nid = e.from_id \
         JOIN nodes dst ON dst.nid = e.to_id \
         WHERE e.from_id IN ({nid_list}) AND e.kind IN ({rels_out}) AND dst.kind IN ({symbol_kinds}) \
         LIMIT {cap};"
    );
    let rows = store.execute_sql(&sql, &BTreeMap::new())?.rows;

    let mut items: Vec<EvidenceItem> = Vec::new();
    let mut seen: HashSet<(String, String, String, Option<i64>)> = HashSet::new();

    for row in &rows {
        let sid = row.first().and_then(Value::as_str).unwrap_or("");
        let sname = row.get(2).and_then(Value::as_str).unwrap_or(sid);
        let sfp = normalize_slashes(row.get(3).and_then(Value::as_str).unwrap_or("")).into_owned();
        let sprops = parse_props_obj(row.get(4));
        let rel_id = row.get(5).and_then(Value::as_i64).unwrap_or(0) as i32;
        let rel_enum = RelationshipKind::from_id(rel_id);
        let rel_str = decode_rel_kind(rel_id).unwrap_or("RELATED");
        let eprops = parse_props_obj(row.get(6));
        let tname = row.get(9).and_then(Value::as_str).unwrap_or("");
        let tkind = NodeKind::from_id(row.get(8).and_then(Value::as_i64).unwrap_or(0) as i32);
        let tprops = parse_props_obj(row.get(10));

        let fp = eprops
            .get("file_path")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(|s| normalize_slashes(s).into_owned())
            .unwrap_or(sfp);
        let (ls, le) = resolve_line_span(&eprops, &sprops, &fp);
        let op = resolve_operation(&eprops, &tprops, rel_enum, rel_str);
        let ev_kind = resolve_evidence_kind(&eprops, rel_enum, tkind);

        if !seen.insert((sid.to_owned(), op.clone(), fp.clone(), ls)) {
            continue;
        }
        items.push(EvidenceItem {
            id: sid.to_owned(),
            kind: ev_kind,
            title: format!("{sname} -> {tname}"),
            operation: op,
            file_path: fp,
            line_start: ls,
            line_end: le,
            confidence: EvidenceConfidence::Recorded,
            caller_symbol: sname.to_owned(),
            target_symbol: tname.to_owned(),
            service_name: String::new(),
            reason: format!("Recorded {rel_str} provenance on '{tname}'"),
        });
    }

    // Include primary discovery site for any matched semantic node not yet represented.
    for node in &matched {
        if items.len() >= cap {
            break;
        }
        if node.file_path.is_empty() {
            continue;
        }
        let ls = extract_positive_i64(&node.props, "line")
            .or_else(|| extract_positive_i64(&node.props, "start_line"))
            .or(Some(1));
        let le = extract_positive_i64(&node.props, "end_line").or(ls);
        let kind_label = node.kind.map(NodeKind::label).unwrap_or("Resource");
        if seen.insert((
            node.id.clone(),
            kind_label.to_owned(),
            node.file_path.clone(),
            ls,
        )) {
            items.push(EvidenceItem {
                id: node.id.clone(),
                kind: classify_evidence_kind(None, node.kind).to_owned(),
                title: node.name.clone(),
                operation: kind_label.to_ascii_uppercase(),
                file_path: node.file_path.clone(),
                line_start: ls,
                line_end: le,
                confidence: EvidenceConfidence::Recorded,
                caller_symbol: node.name.clone(),
                target_symbol: node.name.clone(),
                service_name: String::new(),
                reason: format!("Primary discovery site of {kind_label} '{}'", node.name),
            });
        }
    }

    let primary = &matched[0];
    let total = items.len();
    Ok(Some(NodeEvidenceReport {
        node_id: primary.id.clone(),
        node_kind: primary
            .kind
            .map(NodeKind::label)
            .unwrap_or("Resource")
            .to_owned(),
        node_name: primary.name.clone(),
        total_count: total,
        confidence: EvidenceConfidence::Recorded,
        items,
        warnings: Vec::new(),
    }))
}

/// Full node evidence lookup for CLI (`ce evidence node`) and MCP (`get_evidence`).
pub fn get_node_evidence(
    store: &GraphStore,
    ids: &[String],
    requested_kind: Option<&str>,
    limit: usize,
) -> Result<NodeEvidenceReport> {
    if let Some(recorded) = resolve_recorded_node_evidence(store, ids, requested_kind, limit)? {
        return Ok(recorded);
    }

    let cap = limit.clamp(1, 500);
    let matched = load_matching_nodes(store, ids, requested_kind)?;
    let Some(primary) = matched.first() else {
        return Ok(NodeEvidenceReport {
            node_id: ids.first().cloned().unwrap_or_default(),
            node_kind: requested_kind.unwrap_or("Unknown").to_owned(),
            node_name: ids.first().map(|s| strip_ui_prefix(s)).unwrap_or_default(),
            total_count: 0,
            confidence: EvidenceConfidence::Inferred,
            items: Vec::new(),
            warnings: Vec::new(),
        });
    };

    let scope_nids = expand_scope_member_nids(store, ids)?;
    let mut items = Vec::new();
    let mut seen: HashSet<(String, String, Option<i64>)> = HashSet::new();

    if !scope_nids.is_empty() {
        let ep_kinds = node_kinds_in_sql(&[
            NodeKind::Endpoint,
            NodeKind::EntryPoint,
            NodeKind::Job,
            NodeKind::Topic,
            NodeKind::Table,
        ]);
        let n_fp = resolved_fp_sql("n");
        let sql = format!(
            "SELECT n.id, n.kind, coalesce(n.name, n.id), {n_fp}, json(n.properties) \
             FROM nodes n WHERE n.nid IN ({}) AND n.kind IN ({ep_kinds}) LIMIT {cap};",
            join_i64s(&scope_nids),
        );
        let rows = store.execute_sql(&sql, &BTreeMap::new())?.rows;
        for row in &rows {
            let id = row.first().and_then(Value::as_str).unwrap_or("");
            let nk = NodeKind::from_id(row.get(1).and_then(Value::as_i64).unwrap_or(0) as i32);
            let name = row.get(2).and_then(Value::as_str).unwrap_or(id);
            let fp = normalize_slashes(row.get(3).and_then(Value::as_str).unwrap_or("")).into_owned();
            let props = parse_props_obj(row.get(4));
            let ls = extract_positive_i64(&props, "line")
                .or_else(|| extract_positive_i64(&props, "start_line"));
            let le = extract_positive_i64(&props, "end_line").or(ls);
            if !seen.insert((id.to_owned(), fp.clone(), ls)) {
                continue;
            }
            let nk_label = nk.map(NodeKind::label).unwrap_or("Node");
            items.push(EvidenceItem {
                id: id.to_owned(),
                kind: classify_evidence_kind(None, nk).to_owned(),
                title: name.to_owned(),
                operation: nk_label.to_ascii_uppercase(),
                file_path: fp,
                line_start: ls,
                line_end: le,
                confidence: EvidenceConfidence::Recorded,
                caller_symbol: name.to_owned(),
                target_symbol: primary.name.clone(),
                service_name: primary.name.clone(),
                reason: format!("{nk_label} belonging to '{}'", primary.name),
            });
        }
    }

    let total = items.len();
    Ok(NodeEvidenceReport {
        node_id: primary.id.clone(),
        node_kind: primary
            .kind
            .map(NodeKind::label)
            .unwrap_or("Service")
            .to_owned(),
        node_name: primary.name.clone(),
        total_count: total,
        confidence: EvidenceConfidence::Recorded,
        items,
        warnings: Vec::new(),
    })
}

/// Primary creation-time database evidence resolver using recorded `USES_DB` `evidence_ids`.
pub fn resolve_recorded_database_evidence(
    store: &GraphStore,
    db_id: &str,
    service: Option<&str>,
    limit: usize,
) -> Result<Option<DatabaseEvidenceReport>> {
    let clean = strip_ui_prefix(db_id);
    if clean.is_empty() {
        return Ok(None);
    }
    let cap = limit.clamp(1, 500);
    let db_nodes = load_matching_nodes(store, &[db_id.to_owned()], Some("Database"))?;
    if db_nodes.is_empty() {
        return Ok(None);
    }
    let db_nids: Vec<i64> = db_nodes.iter().map(|n| n.nid).collect();
    let primary_db = &db_nodes[0];

    let svc_clause = if let Some(svc) = service.filter(|s| !s.trim().is_empty()) {
        let svc_nids = resolve_entity_nids(store, &[svc.to_owned()], true)?;
        if svc_nids.is_empty() {
            return Ok(None);
        }
        format!(" AND e.from_id IN ({})", join_i64s(&svc_nids))
    } else {
        String::new()
    };

    let sql = format!(
        "SELECT json(e.properties), coalesce(sf.name, sf.id) \
         FROM edges e \
         JOIN nodes sf ON sf.nid = e.from_id \
         WHERE e.to_id IN ({}) AND e.kind = {}{svc_clause} \
           AND e.properties IS NOT NULL \
           AND json_extract(e.properties, '$.evidence_ids') IS NOT NULL;",
        join_i64s(&db_nids),
        RelationshipKind::UsesDb.id(),
    );
    let rows = store.execute_sql(&sql, &BTreeMap::new())?.rows;
    if rows.is_empty() {
        return Ok(None);
    }

    let mut ordered_identities: Vec<(String, String)> = Vec::new();
    let mut seen_ids: FxHashSet<String> = FxHashSet::default();
    let mut total_recorded_count: u32 = 0;
    let mut any_truncated = false;

    for row in &rows {
        let props = parse_props_obj(row.first());
        let svc_name = row.get(1).and_then(Value::as_str).unwrap_or("").to_owned();
        if let Some(arr) = props.get("evidence_ids").and_then(Value::as_array) {
            for val in arr {
                if let Some(ident) = val.as_str()
                    && seen_ids.insert(ident.to_owned())
                {
                    ordered_identities.push((ident.to_owned(), svc_name.clone()));
                }
            }
        }
        if let Some(cnt) = extract_u32(&props, "evidence_count") {
            total_recorded_count = total_recorded_count.saturating_add(cnt);
        }
        if props
            .get("evidence_truncated")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            any_truncated = true;
        }
    }

    if ordered_identities.is_empty() {
        return Ok(None);
    }

    let effective_count = total_recorded_count.max(ordered_identities.len() as u32);
    let truncated = any_truncated || ordered_identities.len() > cap;
    let (items, warnings) = hydrate_contributing_edges(store, &ordered_identities, cap)?;
    if items.is_empty() {
        return Ok(None);
    }

    let engine = primary_db
        .props
        .get("engine")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("Database")
        .to_owned();
    let schema = primary_db
        .props
        .get("schema")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();

    Ok(Some(DatabaseEvidenceReport {
        database_id: primary_db.id.clone(),
        database_name: primary_db.name.clone(),
        engine,
        schema,
        service_id: service.map(str::to_owned),
        total_count: items.len(),
        evidence_count: effective_count,
        evidence_truncated: truncated,
        confidence: EvidenceConfidence::Recorded,
        items,
        warnings,
    }))
}

/// Full database evidence lookup for CLI (`ce evidence db`) and MCP (`get_evidence`).
pub fn get_database_evidence(
    store: &GraphStore,
    db_id: &str,
    service: Option<&str>,
    limit: usize,
) -> Result<DatabaseEvidenceReport> {
    if let Some(recorded) = resolve_recorded_database_evidence(store, db_id, service, limit)? {
        return Ok(recorded);
    }
    let node_ev = get_node_evidence(store, &[db_id.to_owned()], Some("Database"), limit)?;
    let total = node_ev.items.len();
    Ok(DatabaseEvidenceReport {
        database_id: node_ev.node_id,
        database_name: node_ev.node_name,
        engine: "Database".to_owned(),
        schema: String::new(),
        service_id: service.map(str::to_owned),
        total_count: total,
        evidence_count: total as u32,
        evidence_truncated: false,
        confidence: EvidenceConfidence::Inferred,
        items: node_ev.items,
        warnings: node_ev.warnings,
    })
}

/// Formats an [`EdgeEvidenceReport`] as compact human/agent-readable plain text.
pub fn format_edge_evidence_text(report: &EdgeEvidenceReport) -> String {
    let mut out = String::new();
    let trunc = if report.evidence_truncated {
        " (truncated)"
    } else {
        ""
    };
    let _ = writeln!(
        out,
        "Edge Evidence: {} -[{}]-> {}  [{} shown / {} total{}, confidence={}]",
        report.source_id,
        report.edge_kind,
        report.target_id,
        report.items.len(),
        report.evidence_count,
        trunc,
        report.confidence.as_str(),
    );
    append_items_text(&mut out, &report.items);
    out
}

/// Formats a [`NodeEvidenceReport`] as compact human/agent-readable plain text.
pub fn format_node_evidence_text(report: &NodeEvidenceReport) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Node Evidence: {} ({}) [{} items, confidence={}]",
        report.node_name,
        report.node_kind,
        report.items.len(),
        report.confidence.as_str(),
    );
    append_items_text(&mut out, &report.items);
    out
}

/// Formats a [`DatabaseEvidenceReport`] as compact human/agent-readable plain text.
pub fn format_database_evidence_text(report: &DatabaseEvidenceReport) -> String {
    let mut out = String::new();
    let svc_tag = report
        .service_id
        .as_deref()
        .map(|s| format!(" (service={s})"))
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "Database Evidence: {} [{}]{}  [{} shown / {} total, confidence={}]",
        report.database_name,
        report.engine,
        svc_tag,
        report.items.len(),
        report.evidence_count,
        report.confidence.as_str(),
    );
    append_items_text(&mut out, &report.items);
    out
}

fn append_items_text(out: &mut String, items: &[EvidenceItem]) {
    if items.is_empty() {
        let _ = writeln!(out, "  (no evidence found)");
        return;
    }
    for item in items {
        let loc = match (item.file_path.as_str(), item.line_start) {
            ("", _) => String::new(),
            (fp, Some(l)) => format!(" @ {fp}:{l}"),
            (fp, None) => format!(" @ {fp}"),
        };
        let _ = writeln!(
            out,
            "  - [{}] {} ({}){}",
            item.kind, item.title, item.operation, loc
        );
    }
}

// ---------------------------------------------------------------------------
// Internal batched SQL hydration helpers
// ---------------------------------------------------------------------------

fn hydrate_contributing_edges(
    store: &GraphStore,
    identities: &[(String, String)],
    cap: usize,
) -> Result<(Vec<EvidenceItem>, Vec<String>)> {
    let mut parsed: Vec<(String, RelationshipKind, String, String)> = Vec::new();
    let mut all_node_ids: FxHashSet<String> = FxHashSet::default();
    let mut warnings: Vec<String> = Vec::new();

    for (ident, service_name) in identities.iter().take(cap) {
        if let Some((from_id, rel_kind, to_id)) = RolledUpEvidenceProps::parse_edge_identity(ident)
        {
            all_node_ids.insert(from_id.to_owned());
            all_node_ids.insert(to_id.to_owned());
            parsed.push((
                from_id.to_owned(),
                rel_kind,
                to_id.to_owned(),
                service_name.clone(),
            ));
        } else {
            warnings.push(format!("Malformed evidence identity skipped: {ident}"));
        }
    }
    if parsed.is_empty() {
        return Ok((Vec::new(), warnings));
    }

    // Batch 1: load all referenced nodes in chunks of 250.
    let node_list: Vec<String> = all_node_ids.into_iter().collect();
    let mut nodes_by_id: FxHashMap<String, LoadedNode> = FxHashMap::default();
    for chunk in node_list.chunks(250) {
        let mut params = BTreeMap::new();
        let mut placeholders = Vec::with_capacity(chunk.len());
        for (i, id) in chunk.iter().enumerate() {
            let key = format!("id{i}");
            placeholders.push(format!("@{key}"));
            params.insert(key, json!(id));
        }
        let n_fp = resolved_fp_sql("n");
        let sql = format!(
            "SELECT n.nid, n.id, n.kind, coalesce(n.name, n.id), {n_fp}, json(n.properties) \
             FROM nodes n WHERE n.id IN ({});",
            placeholders.join(", ")
        );
        for row in store.execute_sql(&sql, &params)?.rows {
            if let Some(node) = row_to_loaded_node(&row) {
                nodes_by_id.insert(node.id.clone(), node);
            }
        }
    }

    // Batch 2: load all contributing symbol-level edges in one query by `from_id IN (...) AND to_id IN (...)`.
    let from_nids: FxHashSet<i64> = parsed
        .iter()
        .filter_map(|(f, _, _, _)| nodes_by_id.get(f).map(|n| n.nid))
        .collect();
    let to_nids: FxHashSet<i64> = parsed
        .iter()
        .filter_map(|(_, _, t, _)| nodes_by_id.get(t).map(|n| n.nid))
        .collect();

    let mut edges_by_key: FxHashMap<(i64, RelationshipKind, i64), Map<String, Value>> =
        FxHashMap::default();
    if !from_nids.is_empty() && !to_nids.is_empty() {
        let from_vec: Vec<i64> = from_nids.into_iter().collect();
        let to_vec: Vec<i64> = to_nids.into_iter().collect();
        for f_chunk in from_vec.chunks(250) {
            for t_chunk in to_vec.chunks(250) {
                let sql = format!(
                    "SELECT from_id, to_id, kind, json(properties) \
                     FROM edges WHERE from_id IN ({}) AND to_id IN ({});",
                    join_i64s(f_chunk),
                    join_i64s(t_chunk),
                );
                for row in store.execute_sql(&sql, &BTreeMap::new())?.rows {
                    let from_nid = row.first().and_then(Value::as_i64).unwrap_or(0);
                    let to_nid = row.get(1).and_then(Value::as_i64).unwrap_or(0);
                    let rel_id = row.get(2).and_then(Value::as_i64).unwrap_or(0) as i32;
                    if let Some(kind) = RelationshipKind::from_id(rel_id) {
                        edges_by_key
                            .insert((from_nid, kind, to_nid), parse_props_obj(row.get(3)));
                    }
                }
            }
        }
    }

    let mut items = Vec::with_capacity(parsed.len());
    let mut seen: HashSet<(String, String, String, String, Option<i64>)> = HashSet::new();

    for (from_id, rel_kind, to_id, service_name) in parsed {
        let Some(src) = nodes_by_id.get(&from_id) else {
            continue;
        };
        let Some(dst) = nodes_by_id.get(&to_id) else {
            continue;
        };
        let edge_props = edges_by_key.get(&(src.nid, rel_kind, dst.nid));
        let empty_map = Map::new();
        let eprops = edge_props.unwrap_or(&empty_map);

        let fp = eprops
            .get("file_path")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(|s| normalize_slashes(s).into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| src.file_path.clone());
        let (ls, le) = resolve_line_span(eprops, &src.props, &fp);
        let op = resolve_operation(eprops, &dst.props, Some(rel_kind), rel_kind.label());
        let ev_kind = resolve_evidence_kind(eprops, Some(rel_kind), dst.kind);

        if !seen.insert((src.id.clone(), op.clone(), dst.name.clone(), fp.clone(), ls)) {
            continue;
        }
        items.push(EvidenceItem {
            id: src.id.clone(),
            kind: ev_kind,
            title: format!("{} -> {}", src.name, dst.name),
            operation: op,
            file_path: fp,
            line_start: ls,
            line_end: le,
            confidence: EvidenceConfidence::Recorded,
            caller_symbol: src.name.clone(),
            target_symbol: dst.name.clone(),
            service_name,
            reason: format!(
                "Recorded {} provenance from '{}' to '{}'",
                rel_kind.label(),
                src.name,
                dst.name
            ),
        });
    }

    Ok((items, warnings))
}

fn resolve_entity_nids(
    store: &GraphStore,
    raw_ids: &[String],
    include_project_role_peers: bool,
) -> Result<Vec<i64>> {
    let mut nids: FxHashSet<i64> = FxHashSet::default();
    let matched = load_matching_nodes(store, raw_ids, None)?;
    for n in &matched {
        nids.insert(n.nid);
    }

    if include_project_role_peers && !nids.is_empty() {
        let seed = join_i64s(&nids.iter().copied().collect::<Vec<_>>());
        let wk_sql = node_kinds_in_sql(PROJECT_AND_WORKLOAD_KINDS);
        let rel_sql = rel_kinds_in_sql(&[
            RelationshipKind::BelongsTo,
            RelationshipKind::ImplementedBy,
        ]);
        let sql = format!(
            "SELECT e.to_id FROM edges e JOIN nodes n ON n.nid = e.to_id \
             WHERE e.from_id IN ({seed}) AND e.kind IN ({rel_sql}) AND n.kind IN ({wk_sql}) \
             UNION \
             SELECT e.from_id FROM edges e JOIN nodes n ON n.nid = e.from_id \
             WHERE e.to_id IN ({seed}) AND e.kind IN ({rel_sql}) AND n.kind IN ({wk_sql});"
        );
        for row in store.execute_sql(&sql, &BTreeMap::new())?.rows {
            if let Some(nid) = row.first().and_then(Value::as_i64) {
                nids.insert(nid);
            }
        }
    }

    let mut out: Vec<i64> = nids.into_iter().collect();
    out.sort_unstable();
    Ok(out)
}

fn expand_scope_member_nids(store: &GraphStore, raw_ids: &[String]) -> Result<Vec<i64>> {
    let base = resolve_entity_nids(store, raw_ids, true)?;
    if base.is_empty() {
        return Ok(Vec::new());
    }
    let mut all: FxHashSet<i64> = base.iter().copied().collect();
    let mut frontier = base;
    let contains_rel = rel_kinds_in_sql(&[
        RelationshipKind::Contains,
        RelationshipKind::HasMethod,
        RelationshipKind::Declares,
    ]);
    for _ in 0..3 {
        if frontier.is_empty() || all.len() > 20_000 {
            break;
        }
        let mut next = Vec::new();
        for chunk in frontier.chunks(250) {
            let sql = format!(
                "SELECT DISTINCT to_id FROM edges WHERE from_id IN ({}) AND kind IN ({contains_rel});",
                join_i64s(chunk)
            );
            for row in store.execute_sql(&sql, &BTreeMap::new())?.rows {
                if let Some(nid) = row.first().and_then(Value::as_i64)
                    && all.insert(nid)
                {
                    next.push(nid);
                }
            }
        }
        frontier = next;
    }
    let mut out: Vec<i64> = all.into_iter().collect();
    out.sort_unstable();
    Ok(out)
}

fn load_matching_nodes(
    store: &GraphStore,
    raw_ids: &[String],
    requested_kind: Option<&str>,
) -> Result<Vec<LoadedNode>> {
    let mut out = Vec::new();
    let mut seen: FxHashSet<i64> = FxHashSet::default();
    let kind_filter = requested_kind
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(NodeKind::from_label);
    let wk_sql = node_kinds_in_sql(PROJECT_AND_WORKLOAD_KINDS);
    let res_sql = node_kinds_in_sql(&[
        NodeKind::Database,
        NodeKind::ExternalService,
        NodeKind::Table,
        NodeKind::Topic,
        NodeKind::Endpoint,
        NodeKind::EntryPoint,
        NodeKind::Job,
        NodeKind::Cache,
        NodeKind::Transaction,
        NodeKind::Policy,
        NodeKind::Message,
        NodeKind::Procedure,
    ]);

    for raw in raw_ids {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let clean = strip_ui_prefix(trimmed);
        let mut params = BTreeMap::new();
        params.insert("raw_exact".into(), json!(trimmed));
        params.insert("clean_exact".into(), json!(&clean));
        params.insert("raw".into(), json!(trimmed.to_ascii_lowercase()));
        params.insert("clean".into(), json!(clean.to_ascii_lowercase()));
        let kind_clause = kind_filter
            .map(|k| format!(" AND n.kind = {}", k.id()))
            .unwrap_or_default();
        let n_fp = resolved_fp_sql("n");

        // Fast path 1: exact `idx_nodes_id` lookup (O(log N), < 0.1ms).
        let exact_sql = format!(
            "SELECT n.nid, n.id, n.kind, coalesce(n.name, n.id), {n_fp}, json(n.properties) \
             FROM nodes n \
             WHERE (n.id = @raw_exact OR n.id = @clean_exact){kind_clause} \
             LIMIT 10;"
        );
        let mut rows = store.execute_sql(&exact_sql, &params)?.rows;

        // Fast path 2: indexed `idx_nodes_kind` scan over architectural + resource kinds (~100-300 rows).
        if rows.is_empty() {
            let scoped_kinds = if let Some(k) = kind_filter {
                k.id().to_string()
            } else {
                format!("{wk_sql}, {res_sql}")
            };
            let scoped_sql = format!(
                "SELECT n.nid, n.id, n.kind, coalesce(n.name, n.id), {n_fp}, json(n.properties) \
                 FROM nodes n \
                 WHERE n.kind IN ({scoped_kinds}) \
                   AND (lower(n.id) = @raw OR lower(n.id) = @clean OR lower(coalesce(n.name, '')) = @clean) \
                 ORDER BY CASE WHEN lower(n.id) = @raw THEN 0 WHEN n.kind IN ({wk_sql}) THEN 1 ELSE 2 END \
                 LIMIT 10;"
            );
            rows = store.execute_sql(&scoped_sql, &params)?.rows;
        }

        // Fallback 3: case-insensitive lookup across all kinds (only when no kind filter was specified).
        if rows.is_empty() && kind_filter.is_none() {
            let fallback_sql = format!(
                "SELECT n.nid, n.id, n.kind, coalesce(n.name, n.id), {n_fp}, json(n.properties) \
                 FROM nodes n \
                 WHERE (lower(n.id) = @raw OR lower(n.id) = @clean OR lower(coalesce(n.name, '')) = @clean) \
                 ORDER BY CASE WHEN lower(n.id) = @raw THEN 0 ELSE 1 END \
                 LIMIT 10;"
            );
            rows = store.execute_sql(&fallback_sql, &params)?.rows;
        }

        for row in rows {
            if let Some(node) = row_to_loaded_node(&row)
                && seen.insert(node.nid)
            {
                out.push(node);
            }
        }
    }
    Ok(out)
}

fn resolved_fp_sql(alias: &str) -> String {
    format!(
        "coalesce({}, {alias}.path, '')",
        ce_ontology::node_file_path_sql(alias)
    )
}

fn row_to_loaded_node(row: &[Value]) -> Option<LoadedNode> {
    let nid = row.first().and_then(Value::as_i64)?;
    let id = row.get(1).and_then(Value::as_str)?.to_owned();
    let kind = NodeKind::from_id(row.get(2).and_then(Value::as_i64).unwrap_or(0) as i32);
    let name = row
        .get(3)
        .and_then(Value::as_str)
        .unwrap_or(&id)
        .to_owned();
    let file_path =
        normalize_slashes(row.get(4).and_then(Value::as_str).unwrap_or("")).into_owned();
    let props = parse_props_obj(row.get(5));
    Some(LoadedNode {
        nid,
        id,
        kind,
        name,
        file_path,
        props,
    })
}

fn parse_props_obj(val: Option<&Value>) -> Map<String, Value> {
    match val {
        Some(Value::Object(map)) => map.clone(),
        Some(Value::String(s)) => serde_json::from_str::<Map<String, Value>>(s).unwrap_or_default(),
        _ => Map::new(),
    }
}

fn extract_positive_i64(props: &Map<String, Value>, key: &str) -> Option<i64> {
    props
        .get(key)
        .and_then(|v| {
            v.as_i64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
        })
        .filter(|&n| n > 0)
}

fn extract_u32(props: &Map<String, Value>, key: &str) -> Option<u32> {
    props
        .get(key)
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
        })
        .and_then(|n| u32::try_from(n).ok())
}

/// Resolves exact call-site line span preferring edge provenance (`line`/`line_end`)
/// over the enclosing symbol declaration span (`start_line`/`end_line`).
/// Never synthesizes a fake line `1` when line metadata is absent.
fn resolve_line_span(
    edge_props: &Map<String, Value>,
    source_props: &Map<String, Value>,
    file_path: &str,
) -> (Option<i64>, Option<i64>) {
    let edge_line = extract_positive_i64(edge_props, "line");
    let edge_end = extract_positive_i64(edge_props, "line_end");
    if let Some(ls) = edge_line {
        return (Some(ls), edge_end.or(Some(ls)));
    }
    let sym_start = extract_positive_i64(source_props, "start_line")
        .or_else(|| extract_positive_i64(source_props, "line"));
    if let Some(ls) = sym_start {
        let sym_end = extract_positive_i64(source_props, "end_line").or(Some(ls));
        return (Some(ls), sym_end);
    }
    if !file_path.is_empty() {
        return (Some(1), Some(1));
    }
    (None, None)
}

fn resolve_operation(
    edge_props: &Map<String, Value>,
    target_props: &Map<String, Value>,
    rel: Option<RelationshipKind>,
    rel_label: &str,
) -> String {
    if let Some(op) = edge_props
        .get("operation")
        .or_else(|| edge_props.get("http_method"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return op.to_owned();
    }
    if let Some(m) = target_props
        .get("http_method")
        .or_else(|| target_props.get("method"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return m.to_owned();
    }
    match rel {
        Some(
            RelationshipKind::PublishesTo
            | RelationshipKind::Publishes
            | RelationshipKind::Produces,
        ) => "PUBLISH".to_owned(),
        Some(
            RelationshipKind::SubscribesTo
            | RelationshipKind::Subscribes
            | RelationshipKind::Consumes
            | RelationshipKind::Handles,
        ) => "SUBSCRIBE".to_owned(),
        Some(RelationshipKind::PersistedIn) => "ORM".to_owned(),
        Some(RelationshipKind::Configures) => "CONFIG".to_owned(),
        _ => rel_label.to_owned(),
    }
}

fn resolve_evidence_kind(
    edge_props: &Map<String, Value>,
    rel: Option<RelationshipKind>,
    target_kind: Option<NodeKind>,
) -> String {
    if let Some(k) = edge_props
        .get("evidence_kind")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return k.to_owned();
    }
    classify_evidence_kind(rel, target_kind).to_owned()
}

pub fn classify_evidence_kind(
    rel: Option<RelationshipKind>,
    target_kind: Option<NodeKind>,
) -> &'static str {
    match (rel, target_kind) {
        (Some(RelationshipKind::PersistedIn), _) => "orm",
        (Some(RelationshipKind::Configures), _) => "config",
        (
            Some(
                RelationshipKind::UsesDb
                | RelationshipKind::ReadsFrom
                | RelationshipKind::WritesTo
                | RelationshipKind::QueriesDb
                | RelationshipKind::AccessesTable,
            ),
            _,
        )
        | (_, Some(NodeKind::Database | NodeKind::Table | NodeKind::Query)) => "query",
        (Some(RelationshipKind::PublishesTo | RelationshipKind::Publishes | RelationshipKind::Produces), _) => "publish",
        (Some(RelationshipKind::SubscribesTo | RelationshipKind::Subscribes | RelationshipKind::Consumes | RelationshipKind::Handles), _) => "subscribe",
        (_, Some(NodeKind::Topic)) => "topic",
        (_, Some(NodeKind::Endpoint)) => "endpoint",
        (_, Some(NodeKind::EntryPoint)) => "entrypoint",
        (_, Some(NodeKind::Job)) => "job",
        (_, Some(NodeKind::Cache)) => "cache",
        (_, Some(NodeKind::Transaction)) => "transaction",
        (_, Some(NodeKind::Policy)) => "policy",
        (Some(RelationshipKind::DependsOn | RelationshipKind::Library), _) => "library_call",
        (Some(RelationshipKind::Tests), _) => "test_call",
        _ => "http_call",
    }
}

fn join_i64s(ids: &[i64]) -> String {
    let mut s = String::with_capacity(ids.len() * 6);
    for (i, id) in ids.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        let _ = write!(s, "{id}");
    }
    s
}
