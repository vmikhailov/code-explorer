//! Multi-hop call chain traversal (`get_call_chain`) and 1-hop inbound callers (`get_callers`).

use std::collections::VecDeque;

use ce_ontology::RelationshipKind;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::error::{AnalysisError, Result};
use crate::helpers::{format_location, is_test_location, normalize_slashes};
use crate::models::{CallChainNode, CallChainPath, CallChainReport, CallerEntry, CallersReport};
use crate::service::{val_bool, val_i64, val_str, AnalysisService};

const MAX_CHAINS_RETURNED: usize = 20;

const CALL_CHAIN_RELS: &[RelationshipKind] = &[
    RelationshipKind::Calls,
    RelationshipKind::ServiceCall,
    RelationshipKind::CallsEndpoint,
];

const CALLER_INBOUND_RELS: &[RelationshipKind] = &[
    RelationshipKind::Calls,
    RelationshipKind::ServiceCall,
    RelationshipKind::CallsEndpoint,
    RelationshipKind::UsesType,
    RelationshipKind::UsesDb,
    RelationshipKind::QueriesDb,
    RelationshipKind::PublishesTo,
    RelationshipKind::SubscribesTo,
    RelationshipKind::Triggers,
    RelationshipKind::Implements,
    RelationshipKind::InheritsFrom,
    RelationshipKind::ReadsFrom,
    RelationshipKind::WritesTo,
];

const CALLER_REVERSE_RELS: &[RelationshipKind] = &[
    RelationshipKind::PublishedBy,
    RelationshipKind::SubscribedBy,
    RelationshipKind::AccessedBy,
    RelationshipKind::CalledBy,
    RelationshipKind::ExposedBy,
    RelationshipKind::ImplementedBy,
];

impl<'a> AnalysisService<'a> {
    /// 4a. `get_call_chain`: bounded multi-hop directed call-graph traversal from
    /// `start_function` to `end_function` with cycle protection.
    pub fn call_chain(
        &self,
        start_function: &str,
        end_function: &str,
        max_depth: usize,
    ) -> Result<CallChainReport> {
        let start_trimmed = start_function.trim();
        let end_trimmed = end_function.trim();
        if start_trimmed.is_empty() || end_trimmed.is_empty() {
            return Err(AnalysisError::InvalidArgument(
                "start_function and end_function must not be empty".to_string(),
            ));
        }

        let depth_cap = max_depth.clamp(1, 10);
        let start_nids = self.resolve_function_nids(start_trimmed)?;
        let end_nids: FxHashSet<i64> = self.resolve_function_nids(end_trimmed)?.into_iter().collect();

        if start_nids.is_empty() || end_nids.is_empty() {
            return Ok(CallChainReport {
                start_function: start_trimmed.to_string(),
                end_function: end_trimmed.to_string(),
                max_depth: depth_cap,
                chains_found: 0,
                chains: Vec::new(),
            });
        }

        // BFS frontier expansion by hop level, fetching outgoing CALLS edges in batch per level.
        let mut adj_cache: FxHashMap<i64, Vec<i64>> = FxHashMap::default();
        let mut queue: VecDeque<Vec<i64>> = VecDeque::new();
        for &s in &start_nids {
            queue.push_back(vec![s]);
        }

        let mut found_paths: Vec<Vec<i64>> = Vec::new();

        for _depth in 1..=depth_cap {
            if queue.is_empty() || found_paths.len() >= MAX_CHAINS_RETURNED {
                break;
            }

            // Collect unique frontier nodes not yet expanded
            let level_size = queue.len();
            let mut to_fetch: Vec<i64> = Vec::new();
            let mut seen_fetch: FxHashSet<i64> = FxHashSet::default();
            for path in queue.iter().take(level_size) {
                if let Some(&last) = path.last()
                    && !adj_cache.contains_key(&last)
                    && seen_fetch.insert(last)
                {
                    to_fetch.push(last);
                }
            }

            if !to_fetch.is_empty() {
                for &nid in &to_fetch {
                    adj_cache.entry(nid).or_default();
                }
                let res = self
                    .store
                    .query_function_call_edges(&to_fetch, CALL_CHAIN_RELS)?;
                for row in &res.rows {
                    let from = val_i64(&row[0]);
                    let to = val_i64(&row[1]);
                    if let Some(neighbors) = adj_cache.get_mut(&from)
                        && !neighbors.contains(&to)
                    {
                        neighbors.push(to);
                    }
                }
            }

            for _ in 0..level_size {
                let Some(path) = queue.pop_front() else {
                    break;
                };
                let Some(&last) = path.last() else {
                    continue;
                };
                if let Some(neighbors) = adj_cache.get(&last) {
                    for &next in neighbors {
                        // Cycle protection: never revisit a node already in the current path
                        if path.contains(&next) {
                            continue;
                        }
                        let mut next_path = Vec::with_capacity(path.len() + 1);
                        next_path.extend_from_slice(&path);
                        next_path.push(next);

                        if end_nids.contains(&next) {
                            found_paths.push(next_path);
                            if found_paths.len() >= MAX_CHAINS_RETURNED {
                                break;
                            }
                        } else {
                            queue.push_back(next_path);
                        }
                    }
                }
                if found_paths.len() >= MAX_CHAINS_RETURNED {
                    break;
                }
            }
        }

        // Hydrate node metadata in a single batch query
        let mut unique_nids: Vec<i64> = Vec::new();
        let mut seen_nids: FxHashSet<i64> = FxHashSet::default();
        for p in &found_paths {
            for &nid in p {
                if seen_nids.insert(nid) {
                    unique_nids.push(nid);
                }
            }
        }

        let node_map = self.load_function_nodes(&unique_nids)?;
        let chains: Vec<CallChainPath> = found_paths
            .into_iter()
            .map(|p| {
                let depth = p.len().saturating_sub(1);
                let nodes = p
                    .into_iter()
                    .filter_map(|nid| node_map.get(&nid).cloned())
                    .collect();
                CallChainPath { depth, nodes }
            })
            .collect();

        Ok(CallChainReport {
            start_function: start_trimmed.to_string(),
            end_function: end_trimmed.to_string(),
            max_depth: depth_cap,
            chains_found: chains.len(),
            chains,
        })
    }

    /// 4b. `get_callers`: list 1-hop inbound callers, references, reverse semantic edges,
    /// and type-method callers targeting `target`.
    pub fn callers(
        &self,
        target: &str,
        include_tests: bool,
        limit: usize,
    ) -> Result<CallersReport> {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            return Err(AnalysisError::InvalidArgument(
                "target must not be empty".to_string(),
            ));
        }

        let effective_limit = limit.clamp(1, 500);
        let target_nids = self.resolve_target_nids(trimmed)?;
        if target_nids.is_empty() {
            return Ok(CallersReport {
                target: trimmed.to_string(),
                include_tests,
                total_callers: 0,
                more_callers: 0,
                callers: Vec::new(),
            });
        }

        // 1. Direct inbound edges: (caller)-[r]->(target)
        let direct_res = self
            .store
            .query_direct_callers(&target_nids, CALLER_INBOUND_RELS)?;

        // 2. Type method callers: (target:Type)-[:HAS_METHOD]->(fn:Function)<-[:CALLS]-(caller:Function)
        let type_method_res = self.store.query_type_method_callers(&target_nids)?;

        // 3. Reverse semantic edges: (target)-[r:ACCESSED_BY|CALLED_BY|...]->(caller)
        let reverse_res = self
            .store
            .query_reverse_callers(&target_nids, CALLER_REVERSE_RELS)?;

        let mut seen: FxHashSet<(String, String, String, String)> = FxHashSet::default();
        let mut callers: Vec<CallerEntry> = Vec::new();

        for row in direct_res
            .rows
            .iter()
            .chain(type_method_res.rows.iter())
            .chain(reverse_res.rows.iter())
        {
            let target_name = val_str(&row[0]);
            let target_kind = val_str(&row[1]);
            let owner_name = val_str(&row[2]);
            let raw_caller = val_str(&row[3]);
            let caller_kind = val_str(&row[4]);
            let rel_kind = val_str(&row[5]);
            let project_name = val_str(&row[6]);
            let file_path = val_str(&row[7]);
            let start_line = val_i64(&row[8]);
            let is_test_flag = val_bool(&row[9]);

            if raw_caller.is_empty() {
                continue;
            }
            if !include_tests && (is_test_flag || is_test_location(file_path, project_name)) {
                continue;
            }

            let caller_name = if !owner_name.is_empty() {
                let mut s = String::with_capacity(owner_name.len() + 1 + raw_caller.len());
                s.push_str(owner_name);
                s.push('.');
                s.push_str(raw_caller);
                s
            } else {
                raw_caller.to_string()
            };

            let location = format_location(file_path, start_line);
            let dedup_key = (
                target_name.to_string(),
                caller_name.clone(),
                rel_kind.to_string(),
                location.clone(),
            );
            if seen.insert(dedup_key) {
                callers.push(CallerEntry {
                    target_name: target_name.to_string(),
                    target_kind: target_kind.to_string(),
                    caller_name,
                    caller_kind: caller_kind.to_string(),
                    relationship: rel_kind.to_string(),
                    project_name: project_name.to_string(),
                    location,
                });
            }
        }

        callers.sort_by(|a, b| {
            a.target_name
                .cmp(&b.target_name)
                .then_with(|| a.caller_name.cmp(&b.caller_name))
                .then_with(|| a.location.cmp(&b.location))
        });

        let total_callers = callers.len();
        callers.truncate(effective_limit);
        let more_callers = total_callers.saturating_sub(callers.len());

        Ok(CallersReport {
            target: trimmed.to_string(),
            include_tests,
            total_callers,
            more_callers,
            callers,
        })
    }

    /// Resolve a function identifier (`id`, `symbol`, `Class.Method`, `name`, or substring) to `Function` `nid`s.
    pub(crate) fn resolve_function_nids(&self, identifier: &str) -> Result<Vec<i64>> {
        Ok(self.store.resolve_function_nids(identifier)?)
    }

    /// Resolve a general caller target (function, type, project, table, topic, external service) to `nid`s.
    pub(crate) fn resolve_target_nids(&self, target: &str) -> Result<Vec<i64>> {
        Ok(self.store.resolve_target_nids(target)?)
    }

    fn load_function_nodes(&self, nids: &[i64]) -> Result<FxHashMap<i64, CallChainNode>> {
        let mut map = FxHashMap::with_capacity_and_hasher(nids.len(), Default::default());
        if nids.is_empty() {
            return Ok(map);
        }
        let res = self.store.query_function_nodes_by_nids(nids)?;
        for row in &res.rows {
            let nid = val_i64(&row[0]);
            map.insert(
                nid,
                CallChainNode {
                    id: val_str(&row[1]).to_string(),
                    name: val_str(&row[2]).to_string(),
                    symbol: val_str(&row[3]).to_string(),
                    file_path: normalize_slashes(val_str(&row[4])).into_owned(),
                    start_line: val_i64(&row[5]),
                },
            );
        }
        Ok(map)
    }
}
