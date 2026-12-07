//! Layer 5 ORM table schema & `DataSensitivity` enricher (`OrmSchemaEnricher.cs` + `DataSensitivityEnricher.cs`).

use ce_ontology::{DataSensitivity, NodeKind, RelationshipKind};
use ce_parsers_shared::{ExtractedEdge, ExtractedNode};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::{Value, json};

use crate::sensitivity::classify_table_sensitivity;
use super::{extract_attr_strings, prop};

struct MemberSummary {
    name: String,
    raw_type: String,
    file_path: String,
    attrs: Vec<String>,
    is_const: bool,
}

pub(super) fn enrich_orm_and_sensitivity(
    nodes: &mut [ExtractedNode],
    edges: &[ExtractedEdge],
    registry: &ce_parsers_shared::ParserRegistry,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    enrich_orm_tables(nodes, edges, registry, new_edges);
    enrich_table_sensitivity(nodes);
}

fn enrich_orm_tables(
    nodes: &mut [ExtractedNode],
    edges: &[ExtractedEdge],
    registry: &ce_parsers_shared::ParserRegistry,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    let (table_indices, type_names_by_id, type_ids_by_lower_name, members_by_id) =
        collect_orm_candidates(nodes);

    if table_indices.is_empty() || type_names_by_id.is_empty() {
        return;
    }

    let mut members_by_type: FxHashMap<String, Vec<String>> = FxHashMap::default();
    let mut table_to_entity_id: FxHashMap<String, String> = FxHashMap::default();

    for e in edges {
        match e.kind {
            RelationshipKind::Contains | RelationshipKind::Declares => {
                if type_names_by_id.contains_key(e.from_id.as_str())
                    && members_by_id.contains_key(e.to_id.as_str())
                {
                    members_by_type
                        .entry(e.from_id.clone())
                        .or_default()
                        .push(e.to_id.clone());
                }
            }
            RelationshipKind::ImplementedBy
                if table_indices.contains_key(e.from_id.as_str())
                    && type_names_by_id.contains_key(e.to_id.as_str()) =>
            {
                table_to_entity_id
                    .entry(e.from_id.clone())
                    .or_insert_with(|| e.to_id.clone());
            }
            RelationshipKind::PersistedIn
                if type_names_by_id.contains_key(e.from_id.as_str())
                    && table_indices.contains_key(e.to_id.as_str()) =>
            {
                table_to_entity_id
                    .entry(e.to_id.clone())
                    .or_insert_with(|| e.from_id.clone());
            }
            _ => {}
        }
    }

    for (tbl_id, &tbl_idx) in &table_indices {
        if table_to_entity_id.contains_key(tbl_id) {
            continue;
        }
        if let Some(ename) = prop(&nodes[tbl_idx], "entity_name").and_then(|v| v.as_str())
            && let Some(tid) = type_ids_by_lower_name.get(&ename.to_ascii_lowercase())
        {
            table_to_entity_id.insert(tbl_id.clone(), tid.clone());
        }
    }

    if table_to_entity_id.is_empty() {
        return;
    }

    let mut entity_lower_to_table: FxHashMap<String, (String, String)> = FxHashMap::default();
    for (tbl_id, ent_id) in &table_to_entity_id {
        if let (Some(&tbl_idx), Some(ent_name)) =
            (table_indices.get(tbl_id), type_names_by_id.get(ent_id))
        {
            entity_lower_to_table.insert(
                ent_name.to_ascii_lowercase(),
                (tbl_id.clone(), nodes[tbl_idx].name.clone()),
            );
        }
    }

    let mut seen_fk: FxHashSet<(String, String)> = FxHashSet::default();
    let mut seen_impl: FxHashSet<(String, String)> = FxHashSet::default();
    for e in edges {
        if e.kind == RelationshipKind::References {
            seen_fk.insert((e.from_id.clone(), e.to_id.clone()));
        } else if e.kind == RelationshipKind::ImplementedBy {
            seen_impl.insert((e.from_id.clone(), e.to_id.clone()));
        }
    }

    for (tbl_id, ent_id) in &table_to_entity_id {
        let Some(&tbl_idx) = table_indices.get(tbl_id) else {
            continue;
        };
        let Some(ent_name) = type_names_by_id.get(ent_id) else {
            continue;
        };

        if seen_impl.insert((tbl_id.clone(), ent_id.clone())) {
            new_edges.push(ExtractedEdge::new(
                tbl_id,
                ent_id,
                RelationshipKind::ImplementedBy,
            ));
        }

        if prop(&nodes[tbl_idx], "entity_name").is_none() {
            nodes[tbl_idx].set_prop("entity_name", json!(ent_name));
        }

        let Some(member_ids) = members_by_type.get(ent_id) else {
            continue;
        };
        let cols = build_entity_columns_and_fks(
            tbl_id,
            ent_name,
            member_ids,
            &members_by_id,
            &entity_lower_to_table,
            registry,
            &mut seen_fk,
            new_edges,
        );
        apply_table_columns(&mut nodes[tbl_idx], &cols);
    }
}

type OrmCandidates = (
    FxHashMap<String, usize>,
    FxHashMap<String, String>,
    FxHashMap<String, String>,
    FxHashMap<String, MemberSummary>,
);

fn collect_orm_candidates(nodes: &[ExtractedNode]) -> OrmCandidates {
    let mut table_indices: FxHashMap<String, usize> = FxHashMap::default();
    let mut type_names_by_id: FxHashMap<String, String> = FxHashMap::default();
    let mut type_ids_by_lower_name: FxHashMap<String, String> = FxHashMap::default();
    let mut members_by_id: FxHashMap<String, MemberSummary> = FxHashMap::default();

    for (idx, n) in nodes.iter().enumerate() {
        match n.kind {
            NodeKind::Table => {
                table_indices.insert(n.id.clone(), idx);
            }
            NodeKind::Type => {
                type_names_by_id.insert(n.id.clone(), n.name.clone());
                if !n.name.is_empty() {
                    type_ids_by_lower_name
                        .entry(n.name.to_ascii_lowercase())
                        .or_insert_with(|| n.id.clone());
                }
            }
            NodeKind::Member => {
                members_by_id.insert(n.id.clone(), extract_member_summary(n));
            }
            _ => {}
        }
    }
    (
        table_indices,
        type_names_by_id,
        type_ids_by_lower_name,
        members_by_id,
    )
}

fn extract_member_summary(n: &ExtractedNode) -> MemberSummary {
    let raw_type = prop(n, "data_type")
        .or_else(|| prop(n, "field_type"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_owned();
    let is_const = prop(n, "is_constant")
        .or_else(|| prop(n, "is_const"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let file_path = n
        .file_path
        .as_deref()
        .or(n.path.as_deref())
        .unwrap_or("")
        .to_owned();
    let attrs = extract_attr_strings(n).into_iter().map(str::to_owned).collect();
    MemberSummary {
        name: n.name.clone(),
        raw_type,
        file_path,
        attrs,
        is_const,
    }
}

fn strip_nullable_type(raw_type: &str) -> &str {
    let mut s = raw_type.trim();
    if let Some(stripped) = s.strip_suffix('?') {
        s = stripped.trim();
    }
    if let Some(inner) = s.strip_prefix("Optional[").and_then(|r| r.strip_suffix(']')) {
        s = inner.trim();
    }
    if let Some(inner) = s.strip_prefix("Option<").and_then(|r| r.strip_suffix('>')) {
        s = inner.trim();
    }
    if let Some(pipe_idx) = s.find('|')
        && pipe_idx > 0
    {
        s = s[..pipe_idx].trim();
    }
    s
}

#[allow(clippy::too_many_arguments)]
fn build_entity_columns_and_fks(
    tbl_id: &str,
    ent_name: &str,
    member_ids: &[String],
    members_by_id: &FxHashMap<String, MemberSummary>,
    entity_lower_to_table: &FxHashMap<String, (String, String)>,
    registry: &ce_parsers_shared::ParserRegistry,
    seen_fk: &mut FxHashSet<(String, String)>,
    new_edges: &mut Vec<ExtractedEdge>,
) -> Vec<Value> {
    let mut cols = Vec::new();
    for mid in member_ids {
        let Some(m) = members_by_id.get(mid) else {
            continue;
        };
        let profile = registry.semantic_profile_for_path(&m.file_path);
        if m.is_const || profile.is_orm_collection_type(&m.raw_type) {
            continue;
        }
        let clean_type = strip_nullable_type(&m.raw_type);
        let attr_refs: Vec<&str> = m.attrs.iter().map(String::as_str).collect();

        if !clean_type.is_empty()
            && let Some((nav_tid, nav_tname)) =
                entity_lower_to_table.get(&clean_type.to_ascii_lowercase())
            && nav_tid != tbl_id
        {
            emit_fk_edge(tbl_id, nav_tid, &m.name, nav_tname, seen_fk, new_edges);
            continue;
        }

        let fk_target =
            resolve_fk_target(&m.name, &attr_refs, entity_lower_to_table, tbl_id, profile);
        let mut fk_label: Option<String> = None;
        if let Some((fk_tid, fk_tname)) = fk_target {
            fk_label = Some(format!("{fk_tname}.id"));
            emit_fk_edge(tbl_id, fk_tid, &m.name, fk_tname, seen_fk, new_edges);
        }

        let is_pk = profile.is_orm_primary_key(&m.name, ent_name, &attr_refs);
        let is_nullable = !is_pk && profile.is_orm_nullable(&m.raw_type, &attr_refs);
        let is_unique = profile.is_orm_unique(&attr_refs);

        cols.push(build_column_json(
            &m.name,
            clean_type,
            is_pk,
            is_nullable,
            is_unique,
            fk_label.as_deref(),
        ));
    }
    cols
}

fn apply_table_columns(table_node: &mut ExtractedNode, cols: &[Value]) {
    if cols.is_empty() || prop(table_node, "columns_json").is_some() {
        return;
    }
    if let Ok(serialized) = serde_json::to_string(cols) {
        table_node.set_prop("columns_json", json!(serialized));
    }
    if prop(table_node, "sub_kind").is_none() {
        table_node.set_prop("sub_kind", json!("table"));
    }
}

fn resolve_fk_target<'a>(
    member_name: &str,
    attrs: &[&str],
    entity_lower_to_table: &'a FxHashMap<String, (String, String)>,
    self_tbl_id: &str,
    profile: &ce_parsers_shared::LanguageSemanticProfile,
) -> Option<(&'a str, &'a str)> {
    let stem = if member_name.len() > 2 && member_name.ends_with("Id") {
        Some(&member_name[..member_name.len() - 2])
    } else if member_name.len() > 3 && member_name.to_ascii_lowercase().ends_with("_id") {
        Some(&member_name[..member_name.len() - 3])
    } else {
        None
    };

    if let Some(s) = stem
        && let Some((tid, tname)) = entity_lower_to_table.get(&s.to_ascii_lowercase())
        && tid != self_tbl_id
    {
        return Some((tid.as_str(), tname.as_str()));
    }

    if profile.has_orm_fk_attribute(attrs) {
        for (ent_lower, (tid, tname)) in entity_lower_to_table {
            if tid == self_tbl_id {
                continue;
            }
            if attrs
                .iter()
                .any(|a| a.to_ascii_lowercase().contains(ent_lower.as_str()))
            {
                return Some((tid.as_str(), tname.as_str()));
            }
        }
    }
    None
}

fn emit_fk_edge(
    from_tbl: &str,
    to_tbl: &str,
    col_name: &str,
    target_tbl_name: &str,
    seen_fk: &mut FxHashSet<(String, String)>,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    if seen_fk.insert((from_tbl.to_owned(), to_tbl.to_owned())) {
        new_edges.push(
            ExtractedEdge::new(from_tbl, to_tbl, RelationshipKind::References)
                .with_prop("operation", json!(format!("{col_name}->{target_tbl_name}.id")))
                .with_prop("evidence_kind", json!("orm")),
        );
    }
}

fn build_column_json(
    name: &str,
    clean_type: &str,
    is_pk: bool,
    is_nullable: bool,
    is_unique: bool,
    fk: Option<&str>,
) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("name".into(), json!(name));
    let ty = if clean_type.is_empty() {
        "unknown"
    } else {
        clean_type
    };
    obj.insert("type".into(), json!(ty));
    if is_pk {
        obj.insert("pk".into(), json!(true));
    }
    if !is_nullable {
        obj.insert("nullable".into(), json!(false));
    }
    if is_unique {
        obj.insert("unique".into(), json!(true));
    }
    if let Some(fk_val) = fk {
        obj.insert("fk".into(), json!(fk_val));
    }
    Value::Object(obj)
}

fn enrich_table_sensitivity(nodes: &mut [ExtractedNode]) {
    let mut highest_by_name: FxHashMap<String, DataSensitivity> = FxHashMap::default();
    let mut table_indices: Vec<usize> = Vec::new();

    for (idx, n) in nodes.iter().enumerate() {
        if n.kind != NodeKind::Table {
            continue;
        }
        table_indices.push(idx);
        let existing = prop(n, "sensitivity")
            .and_then(|v| v.as_str())
            .map(DataSensitivity::from_label)
            .unwrap_or(DataSensitivity::Unspecified);

        let classified = if existing != DataSensitivity::Unspecified {
            existing
        } else {
            let ent = prop(n, "entity_name").and_then(|v| v.as_str());
            let cols = extract_column_names(n);
            let col_refs: Vec<&str> = cols.iter().map(String::as_str).collect();
            classify_table_sensitivity(&n.name, ent, &col_refs)
        };

        if classified != DataSensitivity::Unspecified && !n.name.is_empty() {
            let key = n.name.to_ascii_lowercase();
            let entry = highest_by_name
                .entry(key)
                .or_insert(DataSensitivity::Unspecified);
            if classified > *entry {
                *entry = classified;
            }
        }
    }

    for idx in table_indices {
        let key = nodes[idx].name.to_ascii_lowercase();
        if let Some(&best) = highest_by_name.get(&key)
            && best != DataSensitivity::Unspecified
        {
            nodes[idx].set_prop("sensitivity", json!(best.as_str()));
        }
    }
}

fn extract_column_names(table_node: &ExtractedNode) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(raw) = prop(table_node, "columns_json").and_then(|v| v.as_str())
        && let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(raw)
    {
        for item in arr {
            if let Some(n) = item.get("name").and_then(Value::as_str)
                && !n.is_empty()
            {
                out.push(n.to_owned());
            }
        }
    }
    out
}
