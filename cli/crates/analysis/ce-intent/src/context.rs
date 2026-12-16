use std::fmt::Write;

use ce_ontology::{NodeKind, RelationshipKind};
use ce_storage::{normalize_symbol_path, GraphStore, SymbolMatch};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::Value;

use crate::error::{IntentError, Result};
use crate::tokenizer::{parse_task_query, split_identifier_tokens, IntentCategory};
use crate::types::{
    ClusterHit, DataEntityHit, NeighborhoodEdge, RankedFile, RankedSymbol, ReadPlanEntry,
    TaskContextBundle, TaskContextRequest,
};

const CLUSTER_KINDS: &[NodeKind] = &[
    NodeKind::Project,
    NodeKind::Service,
    NodeKind::App,
    NodeKind::Worker,
    NodeKind::CliTool,
    NodeKind::Library,
    NodeKind::SharedLibrary,
    NodeKind::BoundedContext,
    NodeKind::TestSuite,
];

const DATA_ENTITY_KINDS: &[NodeKind] = &[
    NodeKind::Table,
    NodeKind::Database,
    NodeKind::Topic,
    NodeKind::Endpoint,
    NodeKind::Message,
    NodeKind::Cache,
    NodeKind::CloudResource,
];

const NEIGHBORHOOD_RELS: &[RelationshipKind] = &[
    RelationshipKind::Calls,
    RelationshipKind::UsesDb,
    RelationshipKind::ReadsFrom,
    RelationshipKind::WritesTo,
    RelationshipKind::AccessesTable,
    RelationshipKind::Implements,
    RelationshipKind::InheritsFrom,
    RelationshipKind::DependsOn,
    RelationshipKind::ServiceCall,
    RelationshipKind::Handles,
    RelationshipKind::PublishesTo,
    RelationshipKind::SubscribesTo,
];

/// Convenience wrapper for `get_task_context` using default request limits.
pub fn get_task_context_for_query(store: &GraphStore, task: &str) -> Result<TaskContextBundle> {
    get_task_context(store, &TaskContextRequest::new(task))
}

/// Matches a user task description against graph symbols, files, cached intents,
/// architecture clusters, and 1-hop call/data neighborhoods to produce a compact ranked context bundle.
pub fn get_task_context(
    store: &GraphStore,
    req: &TaskContextRequest,
) -> Result<TaskContextBundle> {
    let task_trimmed = req.task.trim();
    if task_trimmed.is_empty() {
        return Err(IntentError::InvalidQuery(
            "task description must not be empty".to_string(),
        ));
    }

    let parsed = parse_task_query(task_trimmed);
    let include_tests = req.include_tests || parsed.mentions_tests;
    let project_filter = req
        .project_filter
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    // 1. Collect candidate symbols from exact identifiers and extracted keywords.
    let mut symbol_acc: FxHashMap<String, SymbolAccumulator> = FxHashMap::default();
    let per_term_limit = (req.max_symbols.saturating_mul(2)).clamp(12, 40);

    for ident in &parsed.exact_identifiers {
        let hits = store.find_symbols(ident, None, project_filter, per_term_limit)?;
        for hit in hits {
            if !include_tests && is_test_symbol(&hit) {
                continue;
            }
            let boost = 2.4 * hit.score + intent_kind_bonus(&hit.kind, &parsed.intents);
            accumulate_symbol(&mut symbol_acc, hit, ident, boost);
        }
    }

    for kw in parsed.keywords.iter().take(10) {
        let hits = store.find_symbols(kw, None, project_filter, per_term_limit)?;
        // IDF-like specificity factor: fewer matches -> higher information content.
        let idf = 1.0 + (1.0 / ((hits.len() as f32) + 2.0)).min(0.6);
        for hit in hits {
            if !include_tests && is_test_symbol(&hit) {
                continue;
            }
            let base = hit.score * idf + intent_kind_bonus(&hit.kind, &parsed.intents);
            accumulate_symbol(&mut symbol_acc, hit, kw, base);
        }
    }

    // 2. Also search file paths and cached `intents` table for keyword matches.
    let intent_rows = query_matching_intents(store, &parsed.keywords, project_filter, 32)?;
    let mut file_intent_meta: FxHashMap<String, FileIntentMeta> = FxHashMap::default();
    for row in intent_rows {
        file_intent_meta.insert(row.file_path.clone(), row);
    }
    let test_files = if !include_tests && !file_intent_meta.is_empty() {
        load_test_file_paths(store)
    } else {
        FxHashSet::default()
    };

    // 3. Re-score symbols with multi-term coverage bonus and file-path token overlap.
    let mut ranked_symbols: Vec<RankedSymbol> = symbol_acc
        .into_values()
        .map(|mut acc| {
            // Multi-term match synergy (BM25-inspired diminishing returns + coverage).
            let term_count = acc.matched_terms.len() as f32;
            if term_count > 1.0 {
                acc.score += (term_count - 1.0) * 0.45;
            }

            if let Some(ref fp) = acc.file_path {
                let fp_tokens = split_identifier_tokens(fp);
                let mut overlap = 0usize;
                for kw in &parsed.keywords {
                    if fp_tokens.iter().any(|t| t == kw) {
                        overlap += 1;
                    }
                }
                if overlap > 0 {
                    acc.score += (overlap as f32) * 0.25;
                }
                if let Some(meta) = file_intent_meta.get(fp) {
                    acc.score += meta.score * 0.4;
                }
            }

            acc.matched_terms.sort();
            acc.matched_terms.dedup();

            RankedSymbol {
                node_id: acc.node_id,
                name: acc.name,
                full_name: acc.full_name,
                kind: acc.kind,
                file_path: acc.file_path,
                start_line: acc.start_line,
                project: acc.project,
                score: round2(acc.score),
                matched_terms: acc.matched_terms,
            }
        })
        .collect();

    ranked_symbols.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.node_id.cmp(&b.node_id))
    });
    ranked_symbols.truncate(req.max_symbols);

    // 4. Aggregate ranked files from matched symbols + file intent matches.
    let mut files = build_ranked_files(
        &ranked_symbols,
        &file_intent_meta,
        &test_files,
        include_tests,
        req.max_files,
    );

    // 5. Discover architecture clusters (projects/services/libraries/bounded contexts).
    let mut architecture_clusters = build_architecture_clusters(
        store,
        &ranked_symbols,
        &parsed.keywords,
        project_filter,
        include_tests,
    )?;

    // 6. Expand 1-hop call & data neighborhood around top seed symbols.
    let seed_ids: Vec<&str> = ranked_symbols
        .iter()
        .take(8)
        .map(|s| s.node_id.as_str())
        .collect();
    let call_neighborhood =
        query_call_neighborhood(store, &seed_ids, req.max_neighborhood_edges)?;

    // 7. Collect data entities (tables, databases, topics, endpoints) from symbols & neighborhood.
    let data_entities = collect_data_entities(&ranked_symbols, &call_neighborhood);

    // 8. Apply `.ce/domains.json` overrides if workspace_root is supplied.
    if let Some(ref ws_root) = req.workspace_root {
        apply_configured_domains(ws_root, &mut files, &mut architecture_clusters);
    }

    // 9. Build surgical readPlan, inbound callers/routes, outbound side-effects, and service methods.
    let read_plan = build_read_plan(store, &ranked_symbols);
    let seed_id_set: FxHashSet<&str> = seed_ids.iter().copied().collect();
    let (inbound_callers_and_routes, outbound_side_effects) =
        summarize_neighborhood_flows(&call_neighborhood, &seed_id_set);
    let service_methods: Vec<String> = ranked_symbols
        .iter()
        .filter(|s| s.kind == "Function")
        .take(10)
        .map(|s| s.full_name.clone())
        .collect();

    // 10. Build compact summary string.
    let summary = build_summary(
        &ranked_symbols,
        &files,
        &architecture_clusters,
        &call_neighborhood,
        &data_entities,
    );

    Ok(TaskContextBundle {
        task: task_trimmed.to_string(),
        extracted_keywords: parsed.keywords,
        exact_identifiers: parsed.exact_identifiers,
        detected_intents: parsed
            .intents
            .into_iter()
            .map(|c| c.as_str().to_string())
            .collect(),
        architecture_clusters,
        symbols: ranked_symbols,
        files,
        read_plan,
        inbound_callers_and_routes,
        outbound_side_effects,
        service_methods,
        guardrails: Vec::new(),
        call_neighborhood,
        data_entities,
        summary,
    })
}

struct SymbolAccumulator {
    node_id: String,
    name: String,
    full_name: String,
    kind: String,
    file_path: Option<String>,
    start_line: Option<i64>,
    project: Option<String>,
    score: f32,
    matched_terms: Vec<String>,
}

fn accumulate_symbol(
    map: &mut FxHashMap<String, SymbolAccumulator>,
    hit: SymbolMatch,
    term: &str,
    delta_score: f32,
) {
    let entry = map
        .entry(hit.node_id.clone())
        .or_insert_with(|| SymbolAccumulator {
            node_id: hit.node_id,
            name: hit.name,
            full_name: hit.full_name,
            kind: hit.kind,
            file_path: hit.file_path,
            start_line: hit.start_line,
            project: hit.project,
            score: 0.0,
            matched_terms: Vec::new(),
        });
    entry.score += delta_score;
    entry.matched_terms.push(term.to_string());
}

fn intent_kind_bonus(kind: &str, intents: &[IntentCategory]) -> f32 {
    let mut bonus = 0.0f32;
    for intent in intents {
        match intent {
            IntentCategory::Api if kind.eq_ignore_ascii_case(NodeKind::Endpoint.label()) => {
                bonus += 0.45
            }
            IntentCategory::Database
                if kind.eq_ignore_ascii_case(NodeKind::Table.label())
                    || kind.eq_ignore_ascii_case(NodeKind::Database.label()) =>
            {
                bonus += 0.45
            }
            IntentCategory::Security if kind.eq_ignore_ascii_case(NodeKind::Policy.label()) => {
                bonus += 0.45
            }
            IntentCategory::Testing
                if matches!(
                    NodeKind::from_label(kind),
                    Some(NodeKind::Test | NodeKind::TestSuite)
                ) =>
            {
                bonus += 0.40
            }
            IntentCategory::Infrastructure
                if kind.eq_ignore_ascii_case(NodeKind::CloudResource.label()) =>
            {
                bonus += 0.45
            }
            _ => {}
        }
    }
    bonus
}

fn is_test_symbol(hit: &SymbolMatch) -> bool {
    hit.is_test
        || matches!(
            NodeKind::from_label(&hit.kind),
            Some(NodeKind::Test | NodeKind::TestSuite)
        )
}

fn load_test_file_paths(store: &GraphStore) -> FxHashSet<String> {
    let mut out = FxHashSet::default();
    if let Ok(res) = store.execute_cypher(
        "MATCH (f:File) WHERE coalesce(f.is_test, false) = true \
         RETURN coalesce(f.file_path, f.path, '')",
        &std::collections::BTreeMap::new(),
    ) {
        for row in res.rows {
            if let Some(raw) = val_as_nonempty(row.first()) {
                out.insert(normalize_symbol_path(&raw).to_ascii_lowercase());
            }
        }
    }
    out
}

struct FileIntentMeta {
    file_path: String,
    domain: Option<String>,
    layer: Option<String>,
    intent_summary: Option<String>,
    score: f32,
}

fn query_matching_intents(
    store: &GraphStore,
    keywords: &[String],
    project_filter: Option<&str>,
    limit: usize,
) -> Result<Vec<FileIntentMeta>> {
    if keywords.is_empty() {
        return Ok(Vec::new());
    }

    let active_kws: Vec<String> = keywords.iter().take(6).cloned().collect();
    let res = store.query_intents_by_keywords(&active_kws, project_filter, limit)?;

    let mut out = Vec::with_capacity(res.rows.len());
    for row in res.rows {
        let raw_fp = val_as_string(row.first()).unwrap_or_default();
        if raw_fp.is_empty() {
            continue;
        }
        let file_path = normalize_symbol_path(&raw_fp);
        let domain = val_as_nonempty(row.get(1));
        let layer = val_as_nonempty(row.get(2));
        let intent_summary = val_as_nonempty(row.get(3));
        let capability = val_as_nonempty(row.get(4));

        // Score by how many keywords appear across path/summary/domain/capability.
        let mut score = 0.0f32;
        let haystack_fp = file_path.to_ascii_lowercase();
        let haystack_sum = intent_summary
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();
        let haystack_dom = domain.as_deref().unwrap_or("").to_ascii_lowercase();
        let haystack_cap = capability.as_deref().unwrap_or("").to_ascii_lowercase();

        for kw in &active_kws {
            let k = kw.as_str();
            if haystack_fp.contains(k) {
                score += 1.0;
            }
            if haystack_sum.contains(k) {
                score += 0.8;
            }
            if haystack_dom.contains(k) || haystack_cap.contains(k) {
                score += 0.6;
            }
        }

        if score > 0.0 {
            out.push(FileIntentMeta {
                file_path,
                domain,
                layer,
                intent_summary,
                score,
            });
        }
    }

    Ok(out)
}

fn build_ranked_files(
    symbols: &[RankedSymbol],
    intent_meta: &FxHashMap<String, FileIntentMeta>,
    test_files: &FxHashSet<String>,
    include_tests: bool,
    max_files: usize,
) -> Vec<RankedFile> {
    struct FileAcc {
        project: Option<String>,
        score: f32,
        symbol_count: usize,
        top_symbols: Vec<String>,
    }

    let mut by_file: FxHashMap<String, FileAcc> = FxHashMap::default();
    for sym in symbols {
        let Some(ref fp) = sym.file_path else {
            continue;
        };
        let entry = by_file.entry(fp.clone()).or_insert_with(|| FileAcc {
            project: sym.project.clone(),
            score: 0.0,
            symbol_count: 0,
            top_symbols: Vec::new(),
        });
        entry.score += sym.score;
        entry.symbol_count += 1;
        if entry.project.is_none() && sym.project.is_some() {
            entry.project = sym.project.clone();
        }
        if entry.top_symbols.len() < 5 && !entry.top_symbols.contains(&sym.name) {
            entry.top_symbols.push(sym.name.clone());
        }
    }

    // Add intent-only files if they weren't already covered by matched symbols.
    for (fp, meta) in intent_meta {
        if !include_tests && test_files.contains(&fp.to_ascii_lowercase()) {
            continue;
        }
        let entry = by_file.entry(fp.clone()).or_insert_with(|| FileAcc {
            project: None,
            score: 0.0,
            symbol_count: 0,
            top_symbols: Vec::new(),
        });
        entry.score += meta.score * 0.75;
    }

    let mut ranked: Vec<RankedFile> = by_file
        .into_iter()
        .map(|(file_path, acc)| {
            let meta = intent_meta.get(&file_path);
            RankedFile {
                file_path,
                project: acc.project,
                score: round2(acc.score),
                symbol_count: acc.symbol_count,
                top_symbols: acc.top_symbols,
                domain: meta.and_then(|m| m.domain.clone()),
                layer: meta.and_then(|m| m.layer.clone()),
                intent_summary: meta.and_then(|m| m.intent_summary.clone()),
            }
        })
        .collect();

    ranked.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| b.symbol_count.cmp(&a.symbol_count))
            .then_with(|| a.file_path.cmp(&b.file_path))
    });
    ranked.truncate(max_files);
    ranked
}

fn build_architecture_clusters(
    store: &GraphStore,
    symbols: &[RankedSymbol],
    keywords: &[String],
    project_filter: Option<&str>,
    include_tests: bool,
) -> Result<Vec<ClusterHit>> {
    // Count how many matched symbols belong to each project/cluster.
    let mut sym_counts: FxHashMap<String, (usize, f32)> = FxHashMap::default();
    for sym in symbols {
        if let Some(ref proj) = sym.project {
            let key = proj.to_ascii_lowercase();
            let entry = sym_counts.entry(key).or_insert((0, 0.0));
            entry.0 += 1;
            entry.1 += sym.score;
        }
    }

    let res = store.query_cluster_nodes(CLUSTER_KINDS, 500)?;
    let mut hits: Vec<ClusterHit> = Vec::new();
    let mut seen_names: FxHashSet<String> = FxHashSet::default();

    for row in res.rows {
        let Some(name) = val_as_nonempty(row.first()) else {
            continue;
        };
        let kind_id = row.get(1).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
        let kind = NodeKind::from_id(kind_id)
            .map(|k| k.label().to_string())
            .unwrap_or_else(|| kind_id.to_string());
        if !include_tests && kind.eq_ignore_ascii_case("TestSuite") {
            continue;
        }
        let path = val_as_nonempty(row.get(2)).map(|p| normalize_symbol_path(&p));
        let domain = val_as_nonempty(row.get(3));

        if let Some(pf) = project_filter {
            let pf_low = pf.to_ascii_lowercase();
            let name_ok = name.to_ascii_lowercase().contains(&pf_low);
            let path_ok = path
                .as_deref()
                .is_some_and(|p| p.to_ascii_lowercase().contains(&pf_low));
            if !name_ok && !path_ok {
                continue;
            }
        }

        let name_low = name.to_ascii_lowercase();
        if !seen_names.insert(name_low.clone()) {
            continue;
        }

        let (matched_symbol_count, sym_score) = sym_counts.get(&name_low).copied().unwrap_or((0, 0.0));
        let mut score = sym_score;

        // Keyword affinity on cluster name, path, and domain.
        let path_low = path.as_deref().unwrap_or("").to_ascii_lowercase();
        let dom_low = domain.as_deref().unwrap_or("").to_ascii_lowercase();
        for kw in keywords {
            if name_low.contains(kw.as_str()) {
                score += 1.5;
            } else if dom_low.contains(kw.as_str()) {
                score += 1.1;
            } else if path_low.contains(kw.as_str()) {
                score += 0.6;
            }
        }

        if score > 0.0 {
            hits.push(ClusterHit {
                name,
                kind,
                path,
                domain,
                matched_symbol_count,
                score: round2(score),
            });
        }
    }

    hits.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| b.matched_symbol_count.cmp(&a.matched_symbol_count))
            .then_with(|| a.name.cmp(&b.name))
    });
    hits.truncate(8);
    Ok(hits)
}

fn query_call_neighborhood(
    store: &GraphStore,
    seed_ids: &[&str],
    limit: usize,
) -> Result<Vec<NeighborhoodEdge>> {
    if seed_ids.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }

    let res = store.query_neighborhood_edges(seed_ids, NEIGHBORHOOD_RELS, limit)?;
    let mut edges = Vec::with_capacity(res.rows.len());
    let mut seen: FxHashSet<(String, i32, String)> = FxHashSet::default();

    for row in res.rows {
        let from_id = val_as_string(row.first()).unwrap_or_default();
        let from_name = val_as_string(row.get(1)).unwrap_or_default();
        let from_kind_id = row.get(2).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
        let rel_id = row.get(3).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
        let to_id = val_as_string(row.get(4)).unwrap_or_default();
        let to_name = val_as_string(row.get(5)).unwrap_or_default();
        let to_kind_id = row.get(6).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
        let file_path = val_as_nonempty(row.get(7)).map(|p| normalize_symbol_path(&p));

        if from_id.is_empty() || to_id.is_empty() || !seen.insert((from_id.clone(), rel_id, to_id.clone())) {
            continue;
        }

        let from_kind = NodeKind::from_id(from_kind_id)
            .map(|k| k.label().to_string())
            .unwrap_or_else(|| from_kind_id.to_string());
        let to_kind = NodeKind::from_id(to_kind_id)
            .map(|k| k.label().to_string())
            .unwrap_or_else(|| to_kind_id.to_string());
        let relationship = RelationshipKind::from_id(rel_id)
            .map(|r| r.label().to_string())
            .unwrap_or_else(|| rel_id.to_string());

        edges.push(NeighborhoodEdge {
            from_id,
            from_name,
            from_kind,
            relationship,
            to_id,
            to_name,
            to_kind,
            file_path,
        });
    }

    Ok(edges)
}

fn collect_data_entities(
    symbols: &[RankedSymbol],
    neighborhood: &[NeighborhoodEdge],
) -> Vec<DataEntityHit> {
    let mut map: FxHashMap<(String, String), DataEntityHit> = FxHashMap::default();

    for sym in symbols {
        if is_data_entity_kind(&sym.kind) {
            let key = (sym.kind.clone(), sym.name.to_ascii_lowercase());
            map.entry(key)
                .and_modify(|e| {
                    if sym.score > e.score {
                        e.score = sym.score;
                    }
                })
                .or_insert_with(|| DataEntityHit {
                    name: sym.name.clone(),
                    kind: sym.kind.clone(),
                    file_path: sym.file_path.clone(),
                    score: sym.score,
                });
        }
    }

    for edge in neighborhood {
        if is_data_entity_kind(&edge.to_kind) {
            let key = (edge.to_kind.clone(), edge.to_name.to_ascii_lowercase());
            map.entry(key).or_insert_with(|| DataEntityHit {
                name: edge.to_name.clone(),
                kind: edge.to_kind.clone(),
                file_path: edge.file_path.clone(),
                score: 0.75,
            });
        }
        if is_data_entity_kind(&edge.from_kind) {
            let key = (edge.from_kind.clone(), edge.from_name.to_ascii_lowercase());
            map.entry(key).or_insert_with(|| DataEntityHit {
                name: edge.from_name.clone(),
                kind: edge.from_kind.clone(),
                file_path: edge.file_path.clone(),
                score: 0.75,
            });
        }
    }

    let mut out: Vec<DataEntityHit> = map.into_values().collect();
    out.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.name.cmp(&b.name))
    });
    out.truncate(12);
    out
}

fn is_data_entity_kind(kind: &str) -> bool {
    DATA_ENTITY_KINDS
        .iter()
        .any(|k| k.label().eq_ignore_ascii_case(kind))
}

fn build_summary(
    symbols: &[RankedSymbol],
    files: &[RankedFile],
    clusters: &[ClusterHit],
    neighborhood: &[NeighborhoodEdge],
    data_entities: &[DataEntityHit],
) -> String {
    let mut s = String::with_capacity(192);
    let _ = write!(
        s,
        "Found {} relevant symbol(s) across {} file(s) and {} architecture cluster(s), with {} neighborhood edge(s) and {} data/surface entit(y/ies).",
        symbols.len(),
        files.len(),
        clusters.len(),
        neighborhood.len(),
        data_entities.len()
    );
    if !clusters.is_empty() {
        s.push_str(" Primary clusters: ");
        for (idx, c) in clusters.iter().take(3).enumerate() {
            if idx > 0 {
                s.push_str(", ");
            }
            s.push_str(&c.name);
        }
        s.push('.');
    }
    s
}

#[inline]
fn round2(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

fn val_as_string(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

fn val_as_nonempty(v: Option<&Value>) -> Option<String> {
    val_as_string(v).and_then(|s| {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

fn build_read_plan(store: &GraphStore, symbols: &[RankedSymbol]) -> Vec<ReadPlanEntry> {
    let mut plan = Vec::new();
    let mut seen_ranges: FxHashSet<(String, i64)> = FxHashSet::default();
    let empty_params = std::collections::BTreeMap::new();

    for sym in symbols.iter().take(10) {
        let Some(ref fp) = sym.file_path else {
            continue;
        };
        let sl = sym.start_line.unwrap_or(1).max(1);
        if !seen_ranges.insert((fp.clone(), sl)) {
            continue;
        }
        let esc_id = sym.node_id.replace('\'', "''");
        let cypher = format!(
            "MATCH (n {{id: '{esc_id}'}}) RETURN coalesce(n.end_line, n.line_end, 0) LIMIT 1"
        );
        let raw_end = store
            .execute_cypher(&cypher, &empty_params)
            .ok()
            .and_then(|r| r.rows.first().and_then(|row| row.first()).and_then(Value::as_i64))
            .unwrap_or(0);
        let el = if raw_end >= sl {
            raw_end.min(sl + 120)
        } else {
            sl + 45
        };
        let reason = if sym.matched_terms.is_empty() {
            format!("Ranked {} match", sym.kind)
        } else {
            format!("Matched terms: {}", sym.matched_terms.join(", "))
        };
        plan.push(ReadPlanEntry {
            file_path: fp.clone(),
            start_line: sl,
            end_line: el,
            symbol: sym.full_name.clone(),
            reason,
        });
    }
    plan
}

fn summarize_neighborhood_flows(
    edges: &[NeighborhoodEdge],
    seed_ids: &FxHashSet<&str>,
) -> (Vec<String>, Vec<String>) {
    let mut inbound = Vec::new();
    let mut outbound = Vec::new();

    for e in edges {
        if seed_ids.contains(e.to_id.as_str()) {
            let entry = format!(
                "{} ({}) -[{}]-> {}",
                e.from_name, e.from_kind, e.relationship, e.to_name
            );
            if inbound.len() < 12 && !inbound.contains(&entry) {
                inbound.push(entry);
            }
        }
        if seed_ids.contains(e.from_id.as_str())
            && matches!(
                e.relationship.as_str(),
                "WRITES_TO"
                    | "READS_FROM"
                    | "USES_DB"
                    | "ACCESSES_TABLE"
                    | "SERVICE_CALL"
                    | "PUBLISHES_TO"
                    | "SUBSCRIBES_TO"
            )
        {
            let entry = format!(
                "{} -[{}]-> {} ({})",
                e.from_name, e.relationship, e.to_name, e.to_kind
            );
            if outbound.len() < 12 && !outbound.contains(&entry) {
                outbound.push(entry);
            }
        }
    }
    (inbound, outbound)
}

fn apply_configured_domains(
    ws_root: &std::path::Path,
    files: &mut [RankedFile],
    clusters: &mut [ClusterHit],
) {
    let domains_path = ce_storage::resolve_ce_data_dir(ws_root).join("domains.json");
    let cfg_opt: Option<Value> = std::fs::read_to_string(&domains_path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok());
    let Some(cfg) = cfg_opt else {
        return;
    };

    let mut overrides: Vec<(String, String)> = Vec::new();
    if let Some(obj) = cfg.get("overrides").and_then(Value::as_object) {
        for (k, v) in obj {
            let dom = v
                .get("domain")
                .and_then(Value::as_str)
                .or_else(|| v.as_str());
            if let Some(d) = dom {
                overrides.push((k.trim().replace('\\', "/").to_ascii_lowercase(), d.trim().to_owned()));
            }
        }
    }
    if overrides.is_empty() {
        return;
    }

    for f in files {
        let lower_fp = f.file_path.to_ascii_lowercase();
        for (pat, dom) in &overrides {
            if lower_fp.starts_with(pat.as_str())
                || f.project
                    .as_deref()
                    .is_some_and(|p| p.eq_ignore_ascii_case(pat))
            {
                f.domain = Some(dom.clone());
                break;
            }
        }
    }
    for c in clusters {
        for (pat, dom) in &overrides {
            if c.name.eq_ignore_ascii_case(pat)
                || c.path
                    .as_deref()
                    .is_some_and(|p| p.to_ascii_lowercase().starts_with(pat.as_str()))
            {
                c.domain = Some(dom.clone());
                break;
            }
        }
    }
}
