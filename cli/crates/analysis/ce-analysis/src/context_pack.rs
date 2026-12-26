//! Task-focused context pack builder (`McpContextPackBuilder.cs` port):
//! concept extraction, anchor resolution, canonical table ownership,
//! module cycle safety, outbound/inbound flows, and optional guardrail traps.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use ce_storage::SymbolMatch;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::Result;
use crate::helpers::{build_cypher_in_list, normalize_slashes};
use crate::models::to_yaml;
use crate::service::{AnalysisService, tokenize_identifier, val_bool, val_i64, val_str};

const STOP_WORDS_CSV: &str = "the and for with from into when after before should must ensure make sure all any that this add implement fix update support handle create new existing only also without across via return returns method function service class file code workspace an is are was were be been by on in to of or as at up out off clean cleanup properly associated related";
const ACTION_VERBS_CSV: &str = "revoke revoked delete deleted remove removed suspend suspended register upgrade trigger sync enable disable reset validate";
const NON_SINGULAR_SUFFIXES: &[&str] = &["ss", "us", "is", "rics", "tics"];

/// Optional gate rule & tolerated baseline keys passed into context pack generation
/// (keeping `ce-analysis` decoupled from `ce-gates` per `SIG-RS-B-003`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ContextGateRule {
    pub id: String,
    pub name: String,
    pub remediation: String,
    pub query: String,
    #[serde(default)]
    pub baseline_keys: BTreeSet<String>,
}

/// Request options for [`AnalysisService::build_task_context_pack`].
#[derive(Debug, Clone, Default)]
pub struct ContextPackRequest {
    pub query: String,
    pub max_anchors: usize,
    pub include_gates: bool,
    pub gate_rules: Vec<ContextGateRule>,
}

impl ContextPackRequest {
    pub fn new(query: impl Into<String>) -> Self {
        Self {
            query: query.into(),
            max_anchors: 8,
            include_gates: true,
            gate_rules: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextAnchor {
    pub symbol: String,
    pub kind: String,
    pub location: String,
    pub concept: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableOwnershipSummary {
    pub table: String,
    pub canonical_owner: String,
    pub owner_methods: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub other_direct_accessors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwningModuleEntry {
    pub module: String,
    pub file_path: String,
    pub provides: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub direct_module_imports: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleWiringSummary {
    pub owning_modules: Vec<OwningModuleEntry>,
    pub import_safety_verdicts: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextActiveRule {
    pub id: String,
    pub status: String,
    pub rule: String,
    pub remediation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyTrapEntry {
    pub file: String,
    pub gate_id: String,
    pub legacy_symbols: Vec<String>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextGuardrails {
    pub suite_status: String,
    pub new_violations_count: usize,
    pub active_rules: Vec<ContextActiveRule>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub legacy_traps_in_subgraph_files: Vec<LegacyTrapEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextReadPlanEntry {
    pub file_path: String,
    pub start_line: i64,
    pub end_line: i64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextPackReport {
    pub query: String,
    pub anchors: Vec<ContextAnchor>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub service_methods: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub outbound_side_effects: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub inbound_callers_and_routes: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub tables_and_canonical_owners: Vec<TableOwnershipSummary>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub module_wiring_and_cycle_safety: Option<ModuleWiringSummary>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub guardrails: Option<ContextGuardrails>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub read_plan: Vec<ContextReadPlanEntry>,
}

/// Extracts camelCase noun compounds (`apiKey`, `usageLimit`) and filtered domain tokens
/// from a natural-language task description (`McpContextPackBuilder.ExtractSearchConcepts`).
pub fn extract_search_concepts(raw_query: &str) -> (Vec<String>, Vec<String>) {
    let words = tokenize_identifier(raw_query);
    let mut domain_tokens: Vec<String> = Vec::new();
    let mut seen_toks: FxHashSet<String> = FxHashSet::default();

    for w in words {
        if w.len() < 2 || is_stop_word(&w) {
            continue;
        }
        let stem = normalize_singular_stem(&w);
        let key = stem.to_ascii_lowercase();
        if seen_toks.insert(key) {
            domain_tokens.push(stem);
        }
    }

    let noun_tokens: Vec<&str> = domain_tokens
        .iter()
        .map(String::as_str)
        .filter(|t| !is_action_verb(t))
        .collect();

    let mut concepts: Vec<String> = Vec::new();
    let mut seen_concepts: FxHashSet<String> = FxHashSet::default();

    for pair in noun_tokens.windows(2) {
        let t1 = pair[0].to_ascii_lowercase();
        let t2 = pair[1];
        let mut chars = t2.chars();
        let camel = match chars.next() {
            Some(first) => {
                let mut s = String::with_capacity(t1.len() + t2.len());
                s.push_str(&t1);
                s.push(first.to_ascii_uppercase());
                s.push_str(&chars.as_str().to_ascii_lowercase());
                s
            }
            None => continue,
        };
        if seen_concepts.insert(camel.to_ascii_lowercase()) {
            concepts.push(camel);
        }
    }

    for tok in &domain_tokens {
        if tok.len() >= 3 && seen_concepts.insert(tok.to_ascii_lowercase()) {
            concepts.push(tok.clone());
        }
    }

    (concepts, domain_tokens)
}

impl<'a> AnalysisService<'a> {
    /// Builds a structured task context pack over the graph store.
    pub fn build_task_context_pack(&self, req: &ContextPackRequest) -> Result<ContextPackReport> {
        self.build_task_context_pack_filtered(req, None, false)
    }

    /// Builds a structured task context pack with optional project scope and test-file toggle.
    pub fn build_task_context_pack_filtered(
        &self,
        req: &ContextPackRequest,
        project_filter: Option<&str>,
        include_tests: bool,
    ) -> Result<ContextPackReport> {
        let trimmed = req.query.trim();
        let clamped_anchors = req.max_anchors.clamp(3, 15);
        let (concepts, domain_tokens) = extract_search_concepts(trimmed);
        let file_flags = self.load_file_classifications();
        let anchors_raw = self.resolve_context_anchors(
            trimmed,
            &concepts,
            &domain_tokens,
            clamped_anchors,
            project_filter,
            include_tests,
            &file_flags,
        )?;

        let mut fn_ids: BTreeSet<String> = BTreeSet::new();
        let mut type_ids: BTreeSet<String> = BTreeSet::new();
        let mut subgraph_files: BTreeSet<String> = BTreeSet::new();
        let mut anchors: Vec<ContextAnchor> = Vec::with_capacity(anchors_raw.len());

        for a in &anchors_raw {
            if a.kind == "Function" {
                fn_ids.insert(a.id.clone());
            } else if a.kind == "Type" {
                type_ids.insert(a.id.clone());
            }
            if !a.file_path.is_empty() {
                subgraph_files.insert(a.file_path.clone());
            }
            let location = if a.start_line > 0 {
                format!("{}:{}", a.file_path, a.start_line)
            } else {
                a.file_path.clone()
            };
            anchors.push(ContextAnchor {
                symbol: a.full_name.clone(),
                kind: a.kind.clone(),
                location,
                concept: a.concept.clone(),
            });
        }

        let (mut all_fn_ids, mut service_types, service_methods, all_target_ids) =
            self.expand_anchor_types_and_functions(&fn_ids, &type_ids, &mut subgraph_files);

        let TablesOwnershipResult {
            tables,
            owner_files,
            owner_fn_ids,
            owner_names,
        } = self.build_tables_and_canonical_owners(
            &concepts,
            &domain_tokens,
            &all_fn_ids,
            &file_flags,
            &mut subgraph_files,
        );
        all_fn_ids.extend(owner_fn_ids);
        service_types.extend(owner_names);

        let module_wiring = self.build_module_wiring_and_cycle_safety(
            &service_types,
            &file_flags,
            &mut subgraph_files,
        );
        let outbound_side_effects = self.expand_outbound_side_effects(&all_fn_ids);
        let inbound_callers_and_routes = self.expand_inbound_callers(&all_target_ids);
        let guardrails = if req.include_gates && !req.gate_rules.is_empty() {
            Some(self.evaluate_context_guardrails(&req.gate_rules, &subgraph_files))
        } else {
            None
        };
        let read_plan = build_read_plan(&anchors_raw, &owner_files);

        Ok(ContextPackReport {
            query: trimmed.to_owned(),
            anchors,
            service_methods,
            outbound_side_effects,
            inbound_callers_and_routes,
            tables_and_canonical_owners: tables,
            module_wiring_and_cycle_safety: module_wiring,
            guardrails,
            read_plan,
        })
    }

    /// Serializes [`AnalysisService::build_task_context_pack`] directly to compact YAML.
    pub fn build_task_context_yaml(&self, req: &ContextPackRequest) -> Result<String> {
        let pack = self.build_task_context_pack(req)?;
        to_yaml(&pack)
    }

    fn load_file_classifications(&self) -> FileClassifications {
        let mut out = FileClassifications::default();
        let q = "MATCH (f:File) \
                 WHERE coalesce(f.is_test, false) = true OR coalesce(f.is_generated, false) = true \
                 RETURN f.path, coalesce(f.is_test, false), coalesce(f.is_generated, false)";
        if let Ok(res) = self.store.execute_cypher(q, &BTreeMap::new()) {
            for row in &res.rows {
                let fp = normalize_slashes(val_str(&row[0])).to_ascii_lowercase();
                if fp.is_empty() {
                    continue;
                }
                if val_bool(&row[1]) {
                    out.test_files.insert(fp.clone());
                }
                if val_bool(&row[2]) {
                    out.generated_files.insert(fp);
                }
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_context_anchors(
        &self,
        full_query: &str,
        concepts: &[String],
        domain_tokens: &[String],
        max_anchors: usize,
        project_filter: Option<&str>,
        include_tests: bool,
        file_flags: &FileClassifications,
    ) -> Result<Vec<AnchorHit>> {
        let mut by_id: FxHashMap<String, AnchorHit> = FxHashMap::default();
        let mut probes: Vec<String> = vec![full_query.to_owned()];
        for c in concepts.iter().take(9) {
            if !probes.iter().any(|p| p.eq_ignore_ascii_case(c)) {
                probes.push(c.clone());
            }
        }
        for tok in domain_tokens {
            if tok.len() >= 3 && !probes.iter().any(|p| p.eq_ignore_ascii_case(tok)) {
                probes.push(tok.clone());
            }
        }

        for probe in &probes {
            let hits = self.store.find_symbols(probe, None, project_filter, 25)?;
            for m in hits {
                merge_anchor_hit(
                    &mut by_id,
                    m,
                    probe,
                    concepts,
                    domain_tokens,
                    include_tests,
                    file_flags,
                );
            }
        }

        let mut list: Vec<AnchorHit> = by_id.into_values().collect();
        list.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        });

        // Balanced selection: guarantee top-scoring coverage across distinct extracted concepts
        // before filling remaining slots by score (with a per-file cap to prevent one file from
        // monopolizing the context pack).
        let mut selected: Vec<AnchorHit> = Vec::with_capacity(max_anchors);
        let mut used_indices: FxHashSet<usize> = FxHashSet::default();
        let mut per_file_count: FxHashMap<String, usize> = FxHashMap::default();

        for concept in concepts.iter().take(max_anchors) {
            if selected.len() >= max_anchors {
                break;
            }
            if let Some((idx, _)) = list.iter().enumerate().find(|(idx, h)| {
                !used_indices.contains(idx)
                    && (h.concept.eq_ignore_ascii_case(concept)
                        || h.name
                            .to_ascii_lowercase()
                            .contains(&concept.to_ascii_lowercase())
                        || h.full_name
                            .to_ascii_lowercase()
                            .contains(&concept.to_ascii_lowercase()))
            }) {
                used_indices.insert(idx);
                *per_file_count.entry(list[idx].file_path.clone()).or_insert(0) += 1;
            }
        }

        for (idx, h) in list.iter().enumerate() {
            if used_indices.len() >= max_anchors {
                break;
            }
            if used_indices.contains(&idx) {
                continue;
            }
            let cnt = per_file_count.get(&h.file_path).copied().unwrap_or(0);
            if !h.file_path.is_empty() && cnt >= 2 {
                continue;
            }
            used_indices.insert(idx);
            *per_file_count.entry(h.file_path.clone()).or_insert(0) += 1;
        }

        let mut picked: Vec<usize> = used_indices.into_iter().collect();
        picked.sort_unstable();
        for idx in picked.into_iter().take(max_anchors) {
            selected.push(AnchorHit {
                id: list[idx].id.clone(),
                name: list[idx].name.clone(),
                full_name: list[idx].full_name.clone(),
                kind: list[idx].kind.clone(),
                file_path: list[idx].file_path.clone(),
                start_line: list[idx].start_line,
                concept: list[idx].concept.clone(),
                score: list[idx].score,
            });
        }
        Ok(selected)
    }

    fn expand_anchor_types_and_functions(
        &self,
        fn_ids: &BTreeSet<String>,
        type_ids: &BTreeSet<String>,
        subgraph_files: &mut BTreeSet<String>,
    ) -> (
        BTreeSet<String>,
        BTreeSet<String>,
        Vec<String>,
        BTreeSet<String>,
    ) {
        let mut all_fn_ids = fn_ids.clone();
        let mut all_type_ids = type_ids.clone();
        let mut service_names = BTreeSet::new();
        let mut method_outlines = Vec::new();
        let mut seen_methods = FxHashSet::default();

        if !fn_ids.is_empty() {
            let in_list = build_cypher_in_list(fn_ids.iter().map(String::as_str));
            let q = format!(
                "MATCH (fn:Function) WHERE fn.id IN [{in_list}] \
                 OPTIONAL MATCH (owner:Type)-[:HAS_METHOD]->(fn) \
                 RETURN fn.id, fn.name, coalesce(owner.id, ''), coalesce(owner.name, ''), \
                        coalesce(fn.file_path, owner.file_path, ''), coalesce(fn.start_line, 0)"
            );
            if let Ok(res) = self.store.execute_cypher(&q, &BTreeMap::new()) {
                for row in &res.rows {
                    let fid = val_str(&row[0]);
                    let fname = val_str(&row[1]);
                    let oid = val_str(&row[2]);
                    let oname = val_str(&row[3]);
                    let fp = normalize_slashes(val_str(&row[4])).into_owned();
                    let line = val_i64(&row[5]);
                    if !oid.is_empty() {
                        all_type_ids.insert(oid.to_owned());
                    }
                    if !oname.is_empty() {
                        service_names.insert(oname.to_owned());
                    }
                    if !fp.is_empty() {
                        subgraph_files.insert(fp);
                    }
                    let label = format_owner_method(oname, fname, line);
                    if !fid.is_empty() && seen_methods.insert(label.clone()) {
                        method_outlines.push(label);
                    }
                }
            }
        }

        if !all_type_ids.is_empty() {
            let in_list = build_cypher_in_list(all_type_ids.iter().map(String::as_str));
            let q = format!(
                "MATCH (t:Type)-[:HAS_METHOD]->(fn:Function) WHERE t.id IN [{in_list}] \
                 RETURN t.name, fn.id, fn.name, coalesce(fn.file_path, t.file_path, ''), \
                        coalesce(fn.start_line, 0) LIMIT 80"
            );
            if let Ok(res) = self.store.execute_cypher(&q, &BTreeMap::new()) {
                for row in &res.rows {
                    let tname = val_str(&row[0]);
                    let fid = val_str(&row[1]);
                    let fname = val_str(&row[2]);
                    let fp = normalize_slashes(val_str(&row[3])).into_owned();
                    let line = val_i64(&row[4]);
                    if !tname.is_empty() {
                        service_names.insert(tname.to_owned());
                    }
                    if !fid.is_empty() {
                        all_fn_ids.insert(fid.to_owned());
                    }
                    if !fp.is_empty() {
                        subgraph_files.insert(fp);
                    }
                    let label = format_owner_method(tname, fname, line);
                    if seen_methods.insert(label.clone()) {
                        method_outlines.push(label);
                    }
                }
            }
        }

        method_outlines.truncate(24);
        let mut all_targets = all_fn_ids.clone();
        all_targets.extend(all_type_ids);
        (all_fn_ids, service_names, method_outlines, all_targets)
    }

    fn build_tables_and_canonical_owners(
        &self,
        concepts: &[String],
        domain_tokens: &[String],
        all_fn_ids: &BTreeSet<String>,
        file_flags: &FileClassifications,
        subgraph_files: &mut BTreeSet<String>,
    ) -> TablesOwnershipResult {
        let mut table_ids: BTreeSet<String> = BTreeSet::new();
        if !all_fn_ids.is_empty() {
            let in_list = build_cypher_in_list(all_fn_ids.iter().take(40).map(String::as_str));
            let q = format!(
                "MATCH (fn:Function)-[:READS_FROM|WRITES_TO]->(t:Table) WHERE fn.id IN [{in_list}] \
                 RETURN DISTINCT t.id LIMIT 8"
            );
            if let Ok(res) = self.store.execute_cypher(&q, &BTreeMap::new()) {
                for row in &res.rows {
                    let tid = val_str(&row[0]);
                    if !tid.is_empty() {
                        table_ids.insert(tid.to_owned());
                    }
                }
            }
        }

        // Prefer specific compound concepts (e.g. `apiKey`, `usageLimit`, `publicDomain`) over
        // short generic words (`key`, `app`) that pull in unrelated tables like `signingKey`.
        let compound_terms: Vec<&String> = concepts
            .iter()
            .filter(|c| c.len() >= 5 && c.chars().any(|ch| ch.is_ascii_uppercase()))
            .collect();
        let fallback_terms: Vec<&String> = concepts
            .iter()
            .chain(domain_tokens.iter())
            .filter(|t| t.len() >= 5)
            .collect();

        for term in compound_terms.into_iter().take(6) {
            if table_ids.len() >= 4 {
                break;
            }
            let mut p = BTreeMap::new();
            p.insert("term".to_owned(), Value::String(term.clone()));
            let q = "MATCH (t:Table) WHERE t.name IS NOT NULL AND toLower(t.name) CONTAINS toLower($term) \
                     RETURN t.id LIMIT 4";
            if let Ok(res) = self.store.execute_cypher(q, &p) {
                for row in &res.rows {
                    let tid = val_str(&row[0]);
                    if !tid.is_empty() {
                        table_ids.insert(tid.to_owned());
                    }
                }
            }
        }

        if table_ids.len() < 2 {
            for term in fallback_terms.into_iter().take(6) {
                if table_ids.len() >= 4 {
                    break;
                }
                let mut p = BTreeMap::new();
                p.insert("term".to_owned(), Value::String(term.clone()));
                let q = "MATCH (t:Table) WHERE t.name IS NOT NULL AND toLower(t.name) CONTAINS toLower($term) \
                         RETURN t.id LIMIT 4";
                if let Ok(res) = self.store.execute_cypher(q, &p) {
                    for row in &res.rows {
                        let tid = val_str(&row[0]);
                        if !tid.is_empty() {
                            table_ids.insert(tid.to_owned());
                        }
                    }
                }
            }
        }

        if table_ids.is_empty() {
            return TablesOwnershipResult::default();
        }

        let id_list = build_cypher_in_list(table_ids.iter().take(4).map(String::as_str));
        let mut entity_dirs: FxHashMap<String, String> = FxHashMap::default();
        let ent_q = format!(
            "MATCH (t:Table) WHERE t.id IN [{id_list}] \
             OPTIONAL MATCH (e:Type)-[:PERSISTED_IN]->(t) \
             OPTIONAL MATCH (t)-[:IMPLEMENTED_BY]->(e2:Type) \
             RETURN t.name, coalesce(e.file_path, e.path, e2.file_path, e2.path, '')"
        );
        if let Ok(res) = self.store.execute_cypher(&ent_q, &BTreeMap::new()) {
            for row in &res.rows {
                let tname = val_str(&row[0]);
                let epath = normalize_slashes(val_str(&row[1]));
                if !tname.is_empty() && !epath.is_empty() {
                    entity_dirs
                        .entry(tname.to_owned())
                        .or_insert_with(|| parent_dir_prefix(&epath));
                }
            }
        }

        let rw_q = format!(
            "MATCH (t:Table)<-[r:WRITES_TO|READS_FROM]-(fn:Function) \
             WHERE t.id IN [{id_list}] AND NOT coalesce(fn.is_test, false) \
             OPTIONAL MATCH (fn)<-[:HAS_METHOD]-(owner:Type) \
             RETURN t.name, type(r), fn.id, fn.name, coalesce(owner.name, ''), \
                    coalesce(fn.file_path, owner.file_path, ''), coalesce(fn.start_line, 0)"
        );
        let Ok(rw_res) = self.store.execute_cypher(&rw_q, &BTreeMap::new()) else {
            return TablesOwnershipResult::default();
        };

        let mut by_table: BTreeMap<String, Vec<AccessRow>> = BTreeMap::new();
        for row in &rw_res.rows {
            let tname = val_str(&row[0]);
            let rtype = val_str(&row[1]);
            let fn_id = val_str(&row[2]);
            let fn_name = val_str(&row[3]);
            let owner = val_str(&row[4]);
            let fp = normalize_slashes(val_str(&row[5])).into_owned();
            let line = val_i64(&row[6]);
            if tname.is_empty() || fn_name.is_empty() || file_flags.is_test(&fp) {
                continue;
            }
            by_table.entry(tname.to_owned()).or_default().push(AccessRow {
                is_write: rtype.eq_ignore_ascii_case("WRITES_TO"),
                fn_id: fn_id.to_owned(),
                fn_name: fn_name.to_owned(),
                owner: owner.to_owned(),
                file_path: fp,
                line,
            });
        }

        let mut summaries = Vec::new();
        let mut owner_files = Vec::new();
        let mut owner_fn_ids = BTreeSet::new();
        let mut owner_names = BTreeSet::new();

        for (tname, rows) in by_table {
            let ent_dir = entity_dirs.get(&tname).map(String::as_str).unwrap_or("");
            let mut grouped: BTreeMap<(String, String), Vec<AccessRow>> = BTreeMap::new();
            for r in rows {
                let key_owner = if r.owner.is_empty() {
                    r.file_path.clone()
                } else {
                    r.owner.clone()
                };
                grouped
                    .entry((key_owner, r.file_path.clone()))
                    .or_default()
                    .push(r);
            }
            let mut scored: Vec<ScoredOwner> = grouped
                .into_iter()
                .map(|((ok, fp), items)| score_owner_group(&tname, ent_dir, &ok, &fp, &items))
                .collect();
            scored.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.owner_key.cmp(&b.owner_key)));

            let Some(canonical) = scored.first() else {
                continue;
            };
            owner_names.insert(canonical.owner_key.clone());
            owner_fn_ids.extend(canonical.fn_ids.iter().cloned());
            if !canonical.file_path.is_empty() {
                subgraph_files.insert(canonical.file_path.clone());
                owner_files.push((
                    canonical.file_path.clone(),
                    format!("Canonical owner of table '{tname}': {}", canonical.owner_key),
                ));
            }
            let canonical_label = if canonical.file_path.is_empty() {
                canonical.owner_key.clone()
            } else {
                format!("{} ({})", canonical.owner_key, canonical.file_path)
            };
            let others = scored
                .iter()
                .skip(1)
                .filter(|o| !file_flags.is_generated_or_migration(&o.file_path))
                .take(1)
                .map(|o| {
                    if o.file_path.is_empty() {
                        o.owner_key.clone()
                    } else {
                        format!("{} ({})", o.owner_key, o.file_path)
                    }
                })
                .collect();
            summaries.push(TableOwnershipSummary {
                table: tname,
                canonical_owner: canonical_label,
                owner_methods: canonical.methods.clone(),
                other_direct_accessors: others,
            });
            if summaries.len() >= 3 {
                break;
            }
        }

        TablesOwnershipResult {
            tables: summaries,
            owner_files,
            owner_fn_ids,
            owner_names,
        }
    }

    fn build_module_wiring_and_cycle_safety(
        &self,
        candidate_services: &BTreeSet<String>,
        file_flags: &FileClassifications,
        subgraph_files: &mut BTreeSet<String>,
    ) -> Option<ModuleWiringSummary> {
        if candidate_services.is_empty() {
            return None;
        }
        let in_list = build_cypher_in_list(candidate_services.iter().take(10).map(String::as_str));
        let q = format!(
            "MATCH (mod:Type)-[:USES_TYPE]->(svc:Type) \
             WHERE mod.name ENDS WITH 'Module' AND svc.name IN [{in_list}] \
               AND NOT coalesce(mod.is_test, false) \
             RETURN svc.name, mod.name, coalesce(mod.file_path, mod.path, '') LIMIT 30"
        );
        let mut modules: BTreeMap<String, (String, BTreeSet<String>)> = BTreeMap::new();
        let mut adj: FxHashMap<String, BTreeSet<String>> = FxHashMap::default();

        if let Ok(res) = self.store.execute_cypher(&q, &BTreeMap::new()) {
            for row in &res.rows {
                let svc = val_str(&row[0]);
                let mod_name = val_str(&row[1]);
                let fp = normalize_slashes(val_str(&row[2])).into_owned();
                if svc.is_empty() || mod_name.is_empty() || file_flags.is_test(&fp) {
                    continue;
                }
                let entry = modules
                    .entry(mod_name.to_owned())
                    .or_insert_with(|| (fp.clone(), BTreeSet::new()));
                entry.1.insert(svc.to_owned());
                if !fp.is_empty() {
                    subgraph_files.insert(fp);
                }
            }
        }

        if !modules.is_empty() {
            let dep_q = "MATCH (a:Type)-[:DEPENDS_ON]->(b:Type) \
                         WHERE a.name ENDS WITH 'Module' AND b.name ENDS WITH 'Module' \
                         RETURN a.name, b.name LIMIT 4000";
            if let Ok(dep_res) = self.store.execute_cypher(dep_q, &BTreeMap::new()) {
                for row in &dep_res.rows {
                    let a = val_str(&row[0]);
                    let b = val_str(&row[1]);
                    if !a.is_empty() && !b.is_empty() && a != b {
                        adj.entry(a.to_owned()).or_default().insert(b.to_owned());
                    }
                }
            }
        } else {
            // Rust v2 graph layout stores DI/module imports as File -[:DEPENDS_ON]-> File.
            self.populate_file_based_module_wiring(
                &in_list,
                file_flags,
                &mut modules,
                &mut adj,
                subgraph_files,
            );
        }

        if modules.is_empty() {
            return None;
        }

        let mod_names: Vec<String> = modules.keys().take(4).cloned().collect();
        let owning_modules = modules
            .into_iter()
            .take(4)
            .map(|(m, (fp, svcs))| OwningModuleEntry {
                direct_module_imports: adj
                    .get(&m)
                    .map(|s| s.iter().take(6).cloned().collect())
                    .unwrap_or_default(),
                module: m,
                file_path: fp,
                provides: svcs.into_iter().collect(),
            })
            .collect();

        let import_safety_verdicts = build_pairwise_module_verdicts(&mod_names, &adj);
        Some(ModuleWiringSummary {
            owning_modules,
            import_safety_verdicts,
        })
    }

    fn populate_file_based_module_wiring(
        &self,
        svc_in_list: &str,
        file_flags: &FileClassifications,
        modules: &mut BTreeMap<String, (String, BTreeSet<String>)>,
        adj: &mut FxHashMap<String, BTreeSet<String>>,
        subgraph_files: &mut BTreeSet<String>,
    ) {
        let svc_q = format!(
            "MATCH (svc:Type) WHERE svc.name IN [{svc_in_list}] AND NOT coalesce(svc.is_test, false) \
             RETURN svc.name, coalesce(svc.file_path, svc.path, '') LIMIT 40"
        );
        let Ok(svc_res) = self.store.execute_cypher(&svc_q, &BTreeMap::new()) else {
            return;
        };
        let mut path_to_svcs: FxHashMap<String, Vec<String>> = FxHashMap::default();
        for row in &svc_res.rows {
            let sname = val_str(&row[0]);
            let spath = normalize_slashes(val_str(&row[1])).into_owned();
            if sname.is_empty() || spath.is_empty() || file_flags.is_test(&spath) {
                continue;
            }
            path_to_svcs.entry(spath).or_default().push(sname.to_owned());
        }
        if path_to_svcs.is_empty() {
            return;
        }

        let mod_types_q = "MATCH (m:Type) WHERE m.name ENDS WITH 'Module' AND NOT coalesce(m.is_test, false) \
                           RETURN m.name, coalesce(m.file_path, m.path, '') LIMIT 2500";
        let Ok(mod_types_res) = self.store.execute_cypher(mod_types_q, &BTreeMap::new()) else {
            return;
        };
        let mut mod_path_to_name: FxHashMap<String, String> = FxHashMap::default();
        for row in &mod_types_res.rows {
            let mname = val_str(&row[0]);
            let mpath = normalize_slashes(val_str(&row[1])).into_owned();
            if mname.is_empty() || mpath.is_empty() || file_flags.is_test(&mpath) {
                continue;
            }
            mod_path_to_name.entry(mpath).or_insert_with(|| mname.to_owned());
        }
        if mod_path_to_name.is_empty() {
            return;
        }

        let svc_paths_in = build_cypher_in_list(path_to_svcs.keys().map(String::as_str));
        let owner_q = format!(
            "MATCH (mf:File)-[:DEPENDS_ON]->(sf:File) \
             WHERE sf.path IN [{svc_paths_in}] \
             RETURN mf.path, sf.path LIMIT 250"
        );
        if let Ok(owner_res) = self.store.execute_cypher(&owner_q, &BTreeMap::new()) {
            for row in &owner_res.rows {
                let mpath = normalize_slashes(val_str(&row[0])).into_owned();
                let spath = normalize_slashes(val_str(&row[1])).into_owned();
                let Some(mname) = mod_path_to_name.get(&mpath) else {
                    continue;
                };
                let Some(svcs) = path_to_svcs.get(&spath) else {
                    continue;
                };
                let entry = modules
                    .entry(mname.clone())
                    .or_insert_with(|| (mpath.clone(), BTreeSet::new()));
                for s in svcs {
                    entry.1.insert(s.clone());
                }
                subgraph_files.insert(mpath);
            }
        }
        if modules.is_empty() {
            return;
        }

        // Expand only the reachable module subgraph from owning modules via batched BFS (fast, exact,
        // avoids SQLite IN-list and LIMIT truncation caps on large monorepos).
        let mut visited_paths: FxHashSet<String> = FxHashSet::default();
        let mut frontier: Vec<String> = modules
            .values()
            .map(|(fp, _)| fp.clone())
            .filter(|fp| !fp.is_empty() && visited_paths.insert(fp.clone()))
            .collect();

        for _depth in 0..8 {
            if frontier.is_empty() {
                break;
            }
            let mut next_frontier: Vec<String> = Vec::new();
            for chunk in frontier.chunks(40) {
                let chunk_in = build_cypher_in_list(chunk.iter().map(String::as_str));
                let dep_q = format!(
                    "MATCH (af:File)-[:DEPENDS_ON]->(bf:File) \
                     WHERE af.path IN [{chunk_in}] \
                     RETURN af.path, bf.path LIMIT 4000"
                );
                if let Ok(dep_res) = self.store.execute_cypher(&dep_q, &BTreeMap::new()) {
                    for row in &dep_res.rows {
                        let ap = normalize_slashes(val_str(&row[0]));
                        let bp = normalize_slashes(val_str(&row[1]));
                        if let (Some(a), Some(b)) = (
                            mod_path_to_name.get(ap.as_ref()),
                            mod_path_to_name.get(bp.as_ref()),
                        ) && a != b
                        {
                            adj.entry(a.clone()).or_default().insert(b.clone());
                            if visited_paths.insert(bp.as_ref().to_owned()) {
                                next_frontier.push(bp.into_owned());
                            }
                        }
                    }
                }
            }
            frontier = next_frontier;
        }
    }

    fn expand_outbound_side_effects(&self, fn_ids: &BTreeSet<String>) -> Vec<String> {
        if fn_ids.is_empty() {
            return Vec::new();
        }
        let in_list = build_cypher_in_list(fn_ids.iter().take(40).map(String::as_str));
        let q = format!(
            "MATCH (fn:Function)-[r:CALLS|PUBLISHES_TO|TRIGGERS|CALLS_ENDPOINT|SERVICE_CALL]->(callee) \
             WHERE fn.id IN [{in_list}] \
             OPTIONAL MATCH (owner:Type)-[:HAS_METHOD]->(fn) \
             OPTIONAL MATCH (calleeOwner:Type)-[:HAS_METHOD]->(callee) \
             RETURN coalesce(owner.name, ''), fn.name, type(r), coalesce(calleeOwner.name, ''), \
                    coalesce(callee.name, '') LIMIT 140"
        );
        let Ok(res) = self.store.execute_cypher(&q, &BTreeMap::new()) else {
            return Vec::new();
        };
        let mut scored: Vec<(u8, String)> = Vec::new();
        let mut seen = FxHashSet::default();
        for row in &res.rows {
            let co = val_str(&row[0]);
            let cn = val_str(&row[1]);
            let rel = val_str(&row[2]);
            let to_o = val_str(&row[3]);
            let to_n = val_str(&row[4]);
            if cn.is_empty() || to_n.is_empty() {
                continue;
            }
            let left = qual_name(co, cn);
            let right = qual_name(to_o, to_n);
            let item = format!("{left} -[{rel}]-> {right}");
            if seen.insert(item.clone()) {
                // Prioritize cross-service/event/cache/queue side effects over generic repository CRUD.
                let prio = if !rel.eq_ignore_ascii_case("CALLS") {
                    0
                } else if !to_o.is_empty()
                    && to_o != co
                    && !to_o.ends_with("Repository")
                    && !to_o.contains("Logger")
                {
                    1
                } else if to_o == co {
                    2
                } else if to_o.ends_with("Repository") {
                    4
                } else {
                    3
                };
                scored.push((prio, item));
            }
        }
        scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        scored.into_iter().take(12).map(|(_, s)| s).collect()
    }

    fn expand_inbound_callers(&self, target_ids: &BTreeSet<String>) -> Vec<String> {
        if target_ids.is_empty() {
            return Vec::new();
        }
        let in_list = build_cypher_in_list(target_ids.iter().take(40).map(String::as_str));
        let q = format!(
            "MATCH (caller)-[r:CALLS|TRIGGERS|SERVICE_CALL]->(target) \
             WHERE target.id IN [{in_list}] \
             OPTIONAL MATCH (callerOwner:Type)-[:HAS_METHOD]->(caller) \
             OPTIONAL MATCH (targetOwner:Type)-[:HAS_METHOD]->(target) \
             RETURN coalesce(callerOwner.name, ''), coalesce(caller.name, ''), type(r), \
                    coalesce(targetOwner.name, ''), coalesce(target.name, '') LIMIT 25"
        );
        let Ok(res) = self.store.execute_cypher(&q, &BTreeMap::new()) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut seen = FxHashSet::default();
        for row in &res.rows {
            if out.len() >= 10 {
                break;
            }
            let co = val_str(&row[0]);
            let cn = val_str(&row[1]);
            let rel = val_str(&row[2]);
            let to_o = val_str(&row[3]);
            let to_n = val_str(&row[4]);
            if cn.is_empty() || to_n.is_empty() {
                continue;
            }
            let item = format!("{} -[{rel}]-> {}", qual_name(co, cn), qual_name(to_o, to_n));
            if seen.insert(item.clone()) {
                out.push(item);
            }
        }
        out
    }

    fn evaluate_context_guardrails(
        &self,
        rules: &[ContextGateRule],
        subgraph_files: &BTreeSet<String>,
    ) -> ContextGuardrails {
        let mut active_rules = Vec::with_capacity(rules.len());
        let mut legacy_traps = Vec::new();
        let mut new_violations = 0usize;

        for rule in rules {
            let mut rule_new = 0usize;
            let mut rule_error = false;
            let mut traps_by_file: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
            if rule.query.trim().is_empty() {
                for key in &rule.baseline_keys {
                    let mut parts = key.splitn(3, '|');
                    let file = normalize_slashes(parts.next().unwrap_or("")).into_owned();
                    let sym = parts.next().unwrap_or("").to_owned();
                    if !file.is_empty()
                        && (subgraph_files.is_empty() || subgraph_files.contains(&file))
                    {
                        traps_by_file.entry(file).or_default().insert(sym);
                    }
                }
            } else {
                match self.store.execute_cypher(&rule.query, &BTreeMap::new()) {
                Ok(res) => {
                    let file_idx = res
                        .columns
                        .iter()
                        .position(|c| c.eq_ignore_ascii_case("file"));
                    let sym_idx = res
                        .columns
                        .iter()
                        .position(|c| c.eq_ignore_ascii_case("symbol"));
                    let tgt_idx = res
                        .columns
                        .iter()
                        .position(|c| c.eq_ignore_ascii_case("target"));
                    for row in &res.rows {
                        let first_obj = row.first().and_then(|v| v.as_object());
                        let first_props = first_obj
                            .and_then(|o| o.get("properties"))
                            .and_then(|v| v.as_object());
                        let node_prop = |keys: &[&str]| -> Option<&str> {
                            for &k in keys {
                                if let Some(s) = first_obj
                                    .and_then(|o| o.get(k))
                                    .and_then(|v| v.as_str())
                                    .filter(|s| !s.is_empty())
                                {
                                    return Some(s);
                                }
                                if let Some(s) = first_props
                                    .and_then(|p| p.get(k))
                                    .and_then(|v| v.as_str())
                                    .filter(|s| !s.is_empty())
                                {
                                    return Some(s);
                                }
                            }
                            None
                        };
                        let file = file_idx
                            .and_then(|i| row.get(i))
                            .map(|v| normalize_slashes(val_str(v)).into_owned())
                            .filter(|s| !s.is_empty())
                            .or_else(|| {
                                node_prop(&["file_path", "path"])
                                    .map(|s| normalize_slashes(s).into_owned())
                            })
                            .or_else(|| {
                                row.first()
                                    .map(|v| normalize_slashes(val_str(v)).into_owned())
                            })
                            .unwrap_or_default();
                        let sym = sym_idx
                            .and_then(|i| row.get(i))
                            .map(|v| val_str(v).to_owned())
                            .filter(|s| !s.is_empty())
                            .or_else(|| node_prop(&["name", "id"]).map(str::to_owned))
                            .or_else(|| row.get(2).map(|v| val_str(v).to_owned()))
                            .unwrap_or_default();
                        let target = tgt_idx
                            .and_then(|i| row.get(i))
                            .map(|v| val_str(v).to_owned())
                            .filter(|s| !s.is_empty())
                            .or_else(|| node_prop(&["id"]).map(str::to_owned))
                            .or_else(|| row.get(3).map(|v| val_str(v).to_owned()))
                            .unwrap_or_default();
                        let key = format!("{file}|{sym}|{target}");
                        let key_alt = if !target.is_empty() {
                            Some(target.as_str())
                        } else {
                            None
                        };
                        if rule.baseline_keys.contains(&key)
                            || key_alt.is_some_and(|k| rule.baseline_keys.contains(k))
                        {
                            if subgraph_files.is_empty() || subgraph_files.contains(&file) {
                                traps_by_file.entry(file).or_default().insert(sym);
                            }
                        } else {
                            rule_new += 1;
                        }
                    }
                }
                Err(_) => {
                    rule_error = true;
                }
                }
            }
            new_violations += rule_new;
            active_rules.push(ContextActiveRule {
                id: rule.id.clone(),
                status: if rule_error {
                    "Error"
                } else if rule_new > 0 {
                    "Failed"
                } else {
                    "Passed"
                }
                .to_owned(),
                rule: rule.name.clone(),
                remediation: rule.remediation.clone(),
            });
            for (file, syms) in traps_by_file {
                legacy_traps.push(LegacyTrapEntry {
                    file,
                    gate_id: rule.id.clone(),
                    legacy_symbols: syms.into_iter().collect(),
                    note: "TOLERATED LEGACY DEBT: do NOT imitate.".to_owned(),
                });
            }
        }

        ContextGuardrails {
            suite_status: if new_violations > 0 { "failed" } else { "passed" }.to_owned(),
            new_violations_count: new_violations,
            active_rules,
            legacy_traps_in_subgraph_files: legacy_traps,
        }
    }
}

#[derive(Default)]
struct TablesOwnershipResult {
    tables: Vec<TableOwnershipSummary>,
    owner_files: Vec<(String, String)>,
    owner_fn_ids: BTreeSet<String>,
    owner_names: BTreeSet<String>,
}

struct AnchorHit {
    id: String,
    name: String,
    full_name: String,
    kind: String,
    file_path: String,
    start_line: i64,
    concept: String,
    score: f32,
}

#[derive(Default)]
struct FileClassifications {
    test_files: FxHashSet<String>,
    generated_files: FxHashSet<String>,
}

impl FileClassifications {
    fn is_test(&self, path: &str) -> bool {
        !path.is_empty() && self.test_files.contains(&normalize_slashes(path).to_ascii_lowercase())
    }

    fn is_generated_or_migration(&self, path: &str) -> bool {
        if path.is_empty() {
            return false;
        }
        let lower = normalize_slashes(path).to_ascii_lowercase();
        self.generated_files.contains(&lower)
            || lower.contains("/migrations/")
            || lower.contains("/upgrade-version-command/")
    }
}

fn merge_anchor_hit(
    by_id: &mut FxHashMap<String, AnchorHit>,
    m: SymbolMatch,
    probe: &str,
    concepts: &[String],
    tokens: &[String],
    include_tests: bool,
    file_flags: &FileClassifications,
) {
    if m.node_id.is_empty() {
        return;
    }
    let fp = m
        .file_path
        .as_deref()
        .map(|p| normalize_slashes(p).into_owned())
        .unwrap_or_default();
    if !include_tests && (m.is_test || file_flags.is_test(&fp)) {
        return;
    }
    let lower = m.name.to_ascii_lowercase();
    let lower_full = m.full_name.to_ascii_lowercase();
    let lower_fp = fp.to_ascii_lowercase();
    let mut bonus = match m.kind.as_str() {
        "Endpoint" | "Function" => 0.50,
        "Table" | "Type" => 0.30,
        "Member" => -0.60,
        _ => 0.0,
    };
    if file_flags.is_generated_or_migration(&fp) {
        bonus -= 1.50;
    }
    for tok in tokens {
        let t = tok.to_ascii_lowercase();
        if lower.contains(&t) || lower_full.contains(&t) {
            bonus += 0.25;
        }
        if lower_fp.contains(&t) {
            bonus += 0.15;
        }
    }
    for c in concepts {
        if c.len() >= 5 && (lower.contains(&c.to_ascii_lowercase()) || lower_full.contains(&c.to_ascii_lowercase())) {
            bonus += 0.45;
        }
    }
    let eff_score = m.score + bonus;
    let concept = concepts
        .iter()
        .find(|c| lower.contains(&c.to_ascii_lowercase()) || lower_full.contains(&c.to_ascii_lowercase()))
        .cloned()
        .unwrap_or_else(|| probe.to_owned());

    match by_id.get_mut(&m.node_id) {
        Some(prev) if eff_score <= prev.score => {}
        _ => {
            by_id.insert(
                m.node_id.clone(),
                AnchorHit {
                    id: m.node_id,
                    name: m.name,
                    full_name: m.full_name,
                    kind: m.kind,
                    file_path: fp,
                    start_line: m.start_line.unwrap_or(0),
                    concept,
                    score: eff_score,
                },
            );
        }
    }
}

struct AccessRow {
    is_write: bool,
    fn_id: String,
    fn_name: String,
    owner: String,
    file_path: String,
    line: i64,
}

struct ScoredOwner {
    owner_key: String,
    file_path: String,
    score: i32,
    methods: Vec<String>,
    fn_ids: Vec<String>,
}

fn score_owner_group(
    table_name: &str,
    entity_dir: &str,
    owner_key: &str,
    file_path: &str,
    items: &[AccessRow],
) -> ScoredOwner {
    let mut writes = FxHashSet::default();
    let mut reads = FxHashSet::default();
    let mut by_fn: BTreeMap<String, (bool, bool, i64)> = BTreeMap::new();
    let mut fn_ids = Vec::new();
    for item in items {
        if item.is_write {
            writes.insert(item.fn_name.as_str());
        } else {
            reads.insert(item.fn_name.as_str());
        }
        let e = by_fn.entry(item.fn_name.clone()).or_insert((false, false, item.line));
        e.0 |= item.is_write;
        e.1 |= !item.is_write;
        if item.line > 0 && (e.2 == 0 || item.line < e.2) {
            e.2 = item.line;
        }
        if !item.fn_id.is_empty() && !fn_ids.contains(&item.fn_id) {
            fn_ids.push(item.fn_id.clone());
        }
    }

    let mut score = (writes.len() as i32) * 4 + (reads.len() as i32) * 2;
    if owner_key.ends_with("Service") || owner_key.ends_with("Repository") {
        score += 5;
    }
    if owner_key.ends_with("Controller") || owner_key.ends_with("Resolver") {
        score -= 8;
    }
    if owner_key.ends_with("Command")
        || file_path.contains("/migrations/")
        || file_path.contains("/commands/")
    {
        score -= 10;
    }
    if owner_key.to_ascii_lowercase().contains(&table_name.to_ascii_lowercase()) {
        score += 8;
    }
    if !entity_dir.is_empty() && file_path.starts_with(entity_dir) {
        score += 6;
    }

    let methods = by_fn
        .into_iter()
        .take(5)
        .map(|(fn_name, (w, r, ln))| {
            let tag = match (w, r) {
                (true, true) => "RW",
                (true, false) => "W",
                _ => "R",
            };
            if ln > 0 {
                format!("{fn_name} [{tag}] (L{ln})")
            } else {
                format!("{fn_name} [{tag}]")
            }
        })
        .collect();

    ScoredOwner {
        owner_key: owner_key.to_owned(),
        file_path: file_path.to_owned(),
        score,
        methods,
        fn_ids,
    }
}

fn build_pairwise_module_verdicts(
    module_names: &[String],
    adj: &FxHashMap<String, BTreeSet<String>>,
) -> Vec<String> {
    let mut prioritized: Vec<(u8, String)> = Vec::new();
    if module_names.len() < 2 {
        return Vec::new();
    }
    for (i, consumer) in module_names.iter().enumerate() {
        for (j, target) in module_names.iter().enumerate() {
            if i == j {
                continue;
            }
            if adj.get(consumer).is_some_and(|deps| deps.contains(target)) {
                prioritized.push((
                    1,
                    format!("ALREADY_IMPORTED: {consumer} already imports {target}."),
                ));
            } else if let Some(path) = shortest_module_path(adj, target, consumer) {
                prioritized.push((
                    0,
                    format!(
                        "CYCLE_WARNING: Importing {target} into {consumer} creates a circular dependency ({} -> {target}).",
                        path.join(" -> ")
                    ),
                ));
            } else {
                prioritized.push((
                    2,
                    format!(
                        "SAFE_DIRECT_IMPORT: {consumer} can import {target} directly (0 reverse paths in module graph; no need to inspect other *.module.ts files)."
                    ),
                ));
            }
        }
    }
    prioritized.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    prioritized.into_iter().take(8).map(|(_, v)| v).collect()
}

fn shortest_module_path(
    adj: &FxHashMap<String, BTreeSet<String>>,
    start: &str,
    goal: &str,
) -> Option<Vec<String>> {
    let mut visited = FxHashSet::default();
    visited.insert(start.to_owned());
    let mut parent: FxHashMap<String, String> = FxHashMap::default();
    let mut queue = VecDeque::new();
    queue.push_back((start.to_owned(), 0usize));

    while let Some((curr, depth)) = queue.pop_front() {
        if depth >= 8 {
            continue;
        }
        let Some(neighbors) = adj.get(&curr) else {
            continue;
        };
        for next in neighbors {
            if !visited.insert(next.clone()) {
                continue;
            }
            parent.insert(next.clone(), curr.clone());
            if next == goal {
                let mut path = Vec::new();
                let mut cur = goal.to_owned();
                loop {
                    path.push(cur.clone());
                    if cur == start {
                        break;
                    }
                    let Some(prev) = parent.get(&cur) else {
                        break;
                    };
                    cur = prev.clone();
                }
                path.reverse();
                return Some(path);
            }
            queue.push_back((next.clone(), depth + 1));
        }
    }
    None
}

fn build_read_plan(
    anchors: &[AnchorHit],
    owner_files: &[(String, String)],
) -> Vec<ContextReadPlanEntry> {
    let mut plan = Vec::new();
    let mut seen = FxHashSet::default();
    for a in anchors {
        if !a.file_path.is_empty() && seen.insert(a.file_path.clone()) {
            let sl = a.start_line.max(1);
            plan.push(ContextReadPlanEntry {
                file_path: a.file_path.clone(),
                start_line: sl,
                end_line: sl + 40,
                reason: format!("Anchor symbol {} ({})", a.full_name, a.concept),
            });
        }
    }
    for (fp, reason) in owner_files {
        if !fp.is_empty() && seen.insert(fp.clone()) {
            plan.push(ContextReadPlanEntry {
                file_path: fp.clone(),
                start_line: 1,
                end_line: 80,
                reason: reason.clone(),
            });
        }
    }
    plan.truncate(4);
    plan
}

fn format_owner_method(owner: &str, method: &str, line: i64) -> String {
    let q = qual_name(owner, method);
    if line > 0 {
        format!("{q} (L{line})")
    } else {
        q
    }
}

fn qual_name(owner: &str, name: &str) -> String {
    if owner.is_empty() {
        name.to_owned()
    } else {
        format!("{owner}.{name}")
    }
}

fn parent_dir_prefix(path: &str) -> String {
    let Some((dir, _)) = path.rsplit_once('/') else {
        return String::new();
    };
    dir.rsplit_once('/').map_or(dir, |(grand, _)| grand).to_owned()
}

fn is_stop_word(word: &str) -> bool {
    STOP_WORDS_CSV
        .split(' ')
        .any(|sw| sw.eq_ignore_ascii_case(word))
}

fn is_action_verb(word: &str) -> bool {
    ACTION_VERBS_CSV
        .split(' ')
        .any(|av| av.eq_ignore_ascii_case(word))
}

fn normalize_singular_stem(word: &str) -> String {
    if word.len() <= 4 {
        return word.to_owned();
    }
    if word.len() > 5 && word.to_ascii_lowercase().ends_with("ies") {
        let mut s = word[..word.len() - 3].to_owned();
        s.push('y');
        return s;
    }
    let lower = word.to_ascii_lowercase();
    if lower.ends_with('s') && !NON_SINGULAR_SUFFIXES.iter().any(|suf| lower.ends_with(suf)) {
        return word[..word.len() - 1].to_owned();
    }
    word.to_owned()
}
