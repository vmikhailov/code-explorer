//! Multi-hop transitive blast radius analysis (`analyze_code_impact`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use ce_ontology::{NodeKind, RelationshipKind};
use rustc_hash::FxHashSet;

use crate::error::{AnalysisError, Result};
use crate::helpers::{classify_risk_level, format_location, normalize_slashes};
use crate::models::{AmbiguousMatch, CodeImpactReport, ImpactDependent};
use crate::service::{val_bool, val_i64, val_str, AnalysisService};

const DIRECT_IMPACT_RELS: &[RelationshipKind] = &[
    RelationshipKind::UsesType,
    RelationshipKind::OfType,
    RelationshipKind::Calls,
    RelationshipKind::ServiceCall,
    RelationshipKind::CallsEndpoint,
    RelationshipKind::Implements,
    RelationshipKind::InheritsFrom,
    RelationshipKind::PublishesTo,
    RelationshipKind::SubscribesTo,
    RelationshipKind::Triggers,
    RelationshipKind::QueriedBy,
    RelationshipKind::PersistedIn,
    RelationshipKind::ReadsFrom,
    RelationshipKind::WritesTo,
];

const TRANSITIVE_IMPACT_RELS: &[RelationshipKind] = &[
    RelationshipKind::Calls,
    RelationshipKind::UsesType,
    RelationshipKind::Implements,
    RelationshipKind::InheritsFrom,
    RelationshipKind::Triggers,
    RelationshipKind::CallsEndpoint,
];

impl<'a> AnalysisService<'a> {
    /// `analyze_code_impact`: compute multi-hop transitive blast radius of modifying
    /// a symbol, aggregating direct dependents, transitive dependents, impacted files,
    /// impacted projects, and overall risk level.
    pub fn analyze_code_impact(
        &self,
        symbol_name: &str,
        max_depth: usize,
        limit: usize,
    ) -> Result<CodeImpactReport> {
        self.analyze_code_impact_scoped(symbol_name, None, None, false, max_depth, limit)
    }

    /// Scoped variant of [`Self::analyze_code_impact`] supporting `--file`, `--project`,
    /// `Project::Symbol`, and cross-project disambiguation unless `allow_all` is set.
    pub fn analyze_code_impact_scoped(
        &self,
        symbol_name: &str,
        file: Option<&str>,
        project: Option<&str>,
        allow_all: bool,
        max_depth: usize,
        limit: usize,
    ) -> Result<CodeImpactReport> {
        let trimmed = symbol_name.trim();
        if trimmed.is_empty() {
            return Err(AnalysisError::InvalidArgument(
                "symbol_name must not be empty".to_string(),
            ));
        }

        let depth_cap = max_depth.clamp(1, 5);
        let effective_limit = limit.clamp(1, 500);
        let candidates = self.resolve_target_candidates(trimmed, file, project)?;
        if candidates.is_empty() {
            let suggestions = self.suggest_similar_symbols(trimmed, project, 5);
            return Ok(CodeImpactReport {
                symbol: trimmed.to_string(),
                resolved: false,
                status: Some("symbol_not_found".to_string()),
                risk_level: String::new(),
                total_dependents: 0,
                more_dependents: 0,
                direct_dependents: Vec::new(),
                transitive_dependents: Vec::new(),
                impacted_files: Vec::new(),
                impacted_projects: Vec::new(),
                ambiguous_matches: Vec::new(),
                suggestions,
            });
        }
        if !allow_all {
            let distinct_projects: BTreeSet<&str> = candidates
                .iter()
                .filter(|c| !c.project.is_empty())
                .map(|c| c.project.as_str())
                .collect();
            if distinct_projects.len() > 1 {
                let mut matches: Vec<AmbiguousMatch> = candidates
                    .into_iter()
                    .map(|c| AmbiguousMatch {
                        symbol: c.name,
                        kind: c.kind,
                        project: c.project,
                        file: c.file_path,
                        line: c.line,
                    })
                    .collect();
                matches.sort_by(|a, b| {
                    a.project
                        .cmp(&b.project)
                        .then_with(|| a.file.cmp(&b.file))
                        .then_with(|| a.line.cmp(&b.line))
                });
                return Ok(CodeImpactReport {
                    symbol: trimmed.to_string(),
                    resolved: false,
                    status: Some("ambiguous".to_string()),
                    risk_level: "AMBIGUOUS".to_string(),
                    total_dependents: 0,
                    more_dependents: 0,
                    direct_dependents: Vec::new(),
                    transitive_dependents: Vec::new(),
                    impacted_files: Vec::new(),
                    impacted_projects: Vec::new(),
                    ambiguous_matches: matches,
                    suggestions: Vec::new(),
                });
            }
        }
        let mut target_nids: Vec<i64> = candidates.into_iter().map(|c| c.nid).collect();

        // Expand Endpoint targets via TRIGGERS -> handler Function (e.g. GraphQL `*.resolve`)
        // so callers/consumers targeting the endpoint's triggered handler are included in blast radius.
        let ep_nid_csv = join_nid_csv(&target_nids);
        let ep_q = format!(
            "MATCH (ep:Endpoint)-[:TRIGGERS]->(fn:Function) \
             WHERE ep.nid IN [{ep_nid_csv}] \
             RETURN fn.nid"
        );
        if let Ok(ep_res) = self.store.execute_cypher(&ep_q, &BTreeMap::new()) {
            for row in &ep_res.rows {
                let fn_nid = val_i64(&row[0]);
                if fn_nid > 0 && !target_nids.contains(&fn_nid) {
                    target_nids.push(fn_nid);
                }
            }
        }

        let target_set: FxHashSet<i64> = target_nids.iter().copied().collect();
        let mut visited: FxHashSet<i64> = target_set.clone();

        let type_kind = NodeKind::Type.id();
        let fn_kind = NodeKind::Function.id();
        let member_kind = NodeKind::Member.id();
        let ep_kind = NodeKind::Endpoint.id();

        let mut direct_items: Vec<ImpactDependent> = Vec::new();
        let mut transitive_items: Vec<ImpactDependent> = Vec::new();
        let mut seen_keys: FxHashSet<(String, String, String)> = FxHashSet::default();
        let mut impacted_files: BTreeSet<String> = BTreeSet::new();
        let mut impacted_projects: BTreeSet<String> = BTreeSet::new();

        // Hop 1: direct inbound edges + type method callers
        let direct_res = self
            .store
            .query_impact_direct_dependents(&target_nids, DIRECT_IMPACT_RELS)?;
        let method_res = self.store.query_impact_type_method_callers(&target_nids)?;

        let mut frontier: Vec<i64> = Vec::new();
        for row in direct_res.rows.iter().chain(method_res.rows.iter()) {
            let dep_nid = val_i64(&row[0]);
            if target_set.contains(&dep_nid) {
                continue;
            }
            let raw_kind_id = val_i64(&row[1]) as i32;
            let kind_label = val_str(&row[2]);
            let sub_kind = val_str(&row[3]);
            let raw_name = val_str(&row[4]);
            let owner_name = val_str(&row[5]);
            let raw_rel = val_str(&row[6]);
            let project_name = val_str(&row[7]);
            let file_path = val_str(&row[8]);
            let start_line = val_i64(&row[9]);
            let is_test_flag = val_bool(&row[10]);

            let (dep_type, dep_name, rel) = format_dependent(
                raw_kind_id,
                kind_label,
                sub_kind,
                raw_name,
                owner_name,
                raw_rel,
                type_kind,
                fn_kind,
                member_kind,
            );
            if dep_name.is_empty() {
                continue;
            }

            let location = format_location(file_path, start_line);
            let is_test = is_test_flag;

            if !file_path.is_empty() {
                impacted_files.insert(normalize_slashes(file_path).into_owned());
            }
            if !project_name.is_empty() {
                impacted_projects.insert(project_name.to_string());
            }

            if seen_keys.insert((dep_type.clone(), dep_name.clone(), location.clone())) {
                direct_items.push(ImpactDependent {
                    dependent_type: dep_type,
                    dependent_name: dep_name,
                    relationship: rel,
                    hop: 1,
                    is_test,
                    project_name: project_name.to_string(),
                    location,
                });
            }

            if visited.insert(dep_nid)
                && (raw_kind_id == fn_kind || raw_kind_id == type_kind || raw_kind_id == ep_kind)
            {
                frontier.push(dep_nid);
            }
        }

        // Hops 2..=depth_cap: bounded transitive callers/dependents with cycle protection
        for hop in 2..=depth_cap {
            if frontier.is_empty() {
                break;
            }
            // Cap frontier expansion per hop for bounded latency on dense hubs
            frontier.truncate(40);
            let hop_res = self
                .store
                .query_impact_transitive_hop(&frontier, TRANSITIVE_IMPACT_RELS, 120)?;
            let mut next_frontier = Vec::new();

            for row in &hop_res.rows {
                let dep_nid = val_i64(&row[0]);
                if !visited.insert(dep_nid) {
                    continue;
                }
                let raw_kind_id = val_i64(&row[1]) as i32;
                let kind_label = val_str(&row[2]);
                let sub_kind = val_str(&row[3]);
                let raw_name = val_str(&row[4]);
                let owner_name = val_str(&row[5]);
                let raw_rel = val_str(&row[6]);
                let project_name = val_str(&row[7]);
                let file_path = val_str(&row[8]);
                let start_line = val_i64(&row[9]);
                let is_test_flag = val_bool(&row[10]);

                let hop_rel = if raw_rel == "CALLS_ENDPOINT" || raw_rel == "TRIGGERS" {
                    raw_rel
                } else {
                    "TRANSITIVE_CALLS"
                };

                let (dep_type, dep_name, _) = format_dependent(
                    raw_kind_id,
                    kind_label,
                    sub_kind,
                    raw_name,
                    owner_name,
                    hop_rel,
                    type_kind,
                    fn_kind,
                    member_kind,
                );
                if dep_name.is_empty() {
                    continue;
                }

                let location = format_location(file_path, start_line);
                let is_test = is_test_flag;

                if !file_path.is_empty() {
                    impacted_files.insert(normalize_slashes(file_path).into_owned());
                }
                if !project_name.is_empty() {
                    impacted_projects.insert(project_name.to_string());
                }

                if seen_keys.insert((dep_type.clone(), dep_name.clone(), location.clone())) {
                    transitive_items.push(ImpactDependent {
                        dependent_type: dep_type,
                        dependent_name: dep_name,
                        relationship: hop_rel.to_string(),
                        hop,
                        is_test,
                        project_name: project_name.to_string(),
                        location,
                    });
                }

                if raw_kind_id == fn_kind || raw_kind_id == type_kind || raw_kind_id == ep_kind {
                    next_frontier.push(dep_nid);
                }
            }

            frontier = next_frontier;
        }

        // Cross-service messaging propagation: if any impacted publisher function/type publishes
        // to a Topic, include downstream subscribers (`(pub)-[:PUBLISHES_TO]->(Topic)<-[:SUBSCRIBES_TO]-(sub)`).
        let pub_nids: Vec<i64> = visited.iter().copied().take(80).collect();
        if !pub_nids.is_empty() {
            let pub_csv = join_nid_csv(&pub_nids);
            let msg_q = format!(
                "MATCH (pub)-[:PUBLISHES_TO]->(t:Topic)<-[:SUBSCRIBES_TO]-(sub) \
                 WHERE pub.nid IN [{pub_csv}] \
                   AND (sub:Function OR sub:Type) \
                 RETURN DISTINCT sub.nid, labels(sub)[0], coalesce(sub.name, ''), \
                        coalesce(sub.project_name, sub.project, ''), \
                        coalesce(sub.file_path, sub.path, ''), \
                        coalesce(sub.start_line, 0), \
                        coalesce(sub.is_test, false), \
                        coalesce(t.name, '') \
                 LIMIT 60"
            );
            if let Ok(msg_res) = self.store.execute_cypher(&msg_q, &BTreeMap::new()) {
                for row in &msg_res.rows {
                    let sub_nid = val_i64(&row[0]);
                    if sub_nid <= 0 || !visited.insert(sub_nid) {
                        continue;
                    }
                    let dep_type = val_str(&row[1]).to_string();
                    let dep_name = val_str(&row[2]).to_string();
                    if dep_name.is_empty() {
                        continue;
                    }
                    let project_name = val_str(&row[3]);
                    let file_path = val_str(&row[4]);
                    let start_line = val_i64(&row[5]);
                    let is_test = val_bool(&row[6]);
                    let topic_name = val_str(&row[7]);
                    let location = format_location(file_path, start_line);
                    if !file_path.is_empty() {
                        impacted_files.insert(normalize_slashes(file_path).into_owned());
                    }
                    if !project_name.is_empty() {
                        impacted_projects.insert(project_name.to_string());
                    }
                    let rel_label = if topic_name.is_empty() {
                        "SUBSCRIBES_TO_EVENT".to_string()
                    } else {
                        format!("SUBSCRIBES_TO:{topic_name}")
                    };
                    if seen_keys.insert((dep_type.clone(), dep_name.clone(), location.clone())) {
                        transitive_items.push(ImpactDependent {
                            dependent_type: dep_type,
                            dependent_name: dep_name,
                            relationship: rel_label,
                            hop: depth_cap.min(3),
                            is_test,
                            project_name: project_name.to_string(),
                            location,
                        });
                    }
                }
            }
        }

        let sort_fn = |a: &ImpactDependent, b: &ImpactDependent| {
            a.is_test
                .cmp(&b.is_test)
                .then_with(|| a.hop.cmp(&b.hop))
                .then_with(|| a.dependent_type.cmp(&b.dependent_type))
                .then_with(|| a.dependent_name.cmp(&b.dependent_name))
        };
        direct_items.sort_by(sort_fn);
        transitive_items.sort_by(sort_fn);

        let total_dependents = direct_items.len() + transitive_items.len();
        let risk_level = classify_risk_level(total_dependents, impacted_projects.len()).to_string();

        // Cap combined direct + transitive items to effective_limit
        if direct_items.len() >= effective_limit {
            direct_items.truncate(effective_limit);
            transitive_items.clear();
        } else {
            let rem = effective_limit - direct_items.len();
            transitive_items.truncate(rem);
        }
        let shown = direct_items.len() + transitive_items.len();
        let more_dependents = total_dependents.saturating_sub(shown);

        Ok(CodeImpactReport {
            symbol: trimmed.to_string(),
            resolved: true,
            status: None,
            risk_level,
            total_dependents,
            more_dependents,
            direct_dependents: direct_items,
            transitive_dependents: transitive_items,
            impacted_files: impacted_files.into_iter().collect(),
            impacted_projects: impacted_projects.into_iter().collect(),
            ambiguous_matches: Vec::new(),
            suggestions: Vec::new(),
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn format_dependent(
    raw_kind_id: i32,
    kind_label: &str,
    sub_kind: &str,
    raw_name: &str,
    owner_name: &str,
    raw_rel: &str,
    type_kind: i32,
    fn_kind: i32,
    member_kind: i32,
) -> (String, String, String) {
    if raw_kind_id == member_kind && !owner_name.is_empty() {
        return (
            "Class".to_string(),
            owner_name.to_string(),
            "INJECTS_TYPE".to_string(),
        );
    }
    let dep_type = if raw_kind_id == type_kind {
        if sub_kind.eq_ignore_ascii_case("class") {
            "Class".to_string()
        } else if sub_kind.eq_ignore_ascii_case("interface") {
            "Interface".to_string()
        } else if !sub_kind.is_empty() {
            sub_kind.to_string()
        } else {
            NodeKind::Type.label().to_string()
        }
    } else if raw_kind_id == fn_kind {
        NodeKind::Function.label().to_string()
    } else {
        kind_label.to_string()
    };

    let dep_name = if raw_kind_id == fn_kind && !owner_name.is_empty() {
        let mut s = String::with_capacity(owner_name.len() + 1 + raw_name.len());
        s.push_str(owner_name);
        s.push('.');
        s.push_str(raw_name);
        s
    } else {
        raw_name.to_string()
    };

    (dep_type, dep_name, raw_rel.to_string())
}

fn join_nid_csv(nids: &[i64]) -> String {
    let mut s = String::with_capacity(nids.len() * 8);
    for (idx, nid) in nids.iter().enumerate() {
        if idx > 0 {
            s.push(',');
        }
        let _ = write!(s, "{nid}");
    }
    s
}
