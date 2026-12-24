//! Hub-separated Leiden workspace clustering (`ce clusters` / `get_workspace_clusters`)
//! and Personalized PageRank subgraph slicing (`ce slice`), ported from C#
//! `WorkspaceSubgraphService.cs` + `WorkspaceSubgraphService.Clustering.cs`.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use ce_ontology::{NodeKind, PROJECT_ROLE_KINDS, RelationshipKind};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::Result;
use crate::helpers::normalize_slashes;
use crate::leiden::{
    compute_hop_distances, detect_leiden_communities, find_weakly_connected_components,
    run_personalized_pagerank,
};
use crate::service::{AnalysisService, val_bool, val_i64, val_str};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClusterUnitDto {
    pub id: String,
    pub name: String,
    pub path: String,
    pub language: String,
    pub is_library: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformHubDto {
    pub name: String,
    pub path: String,
    pub inbound_dependent_units: usize,
    pub inbound_ratio: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceClusterDto {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub unit_count: usize,
    pub internal_weight: f64,
    pub members: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClusterBoundaryEdgeDto {
    pub from_cluster: String,
    pub to_cluster: String,
    pub weight: f64,
    pub edge_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceClustersReport {
    pub raw_project_count: usize,
    pub coarsened_unit_count: usize,
    pub resolution: f64,
    pub hub_threshold: f64,
    pub elapsed_ms: f64,
    pub platform_hubs: Vec<PlatformHubDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_libraries: Option<WorkspaceClusterDto>,
    pub clusters: Vec<WorkspaceClusterDto>,
    pub standalone_units: Vec<String>,
    pub boundary_edges: Vec<ClusterBoundaryEdgeDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlicedUnitDto {
    pub name: String,
    pub path: String,
    pub score: f64,
    pub is_seed: bool,
    pub hop_distance: i32,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub connection_reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceSliceReport {
    pub mode: String,
    pub requested_seeds: Vec<String>,
    pub resolved_seed_units: Vec<String>,
    pub max_units: usize,
    pub alpha: f64,
    pub elapsed_ms: f64,
    pub selected_units: Vec<SlicedUnitDto>,
}

struct WeightedPair {
    from_idx: usize,
    to_idx: usize,
    weight: f64,
    reason: String,
}

impl<'a> AnalysisService<'a> {
    /// Partitions workspace projects/workloads into hub-separated Leiden modularity communities,
    /// shared libraries, standalone units, and cross-cluster boundary edges.
    pub fn partition_workspace_clusters(
        &self,
        cluster_filter: Option<&str>,
        resolution: f64,
        hub_threshold: f64,
        manual_overrides: Option<&Value>,
    ) -> Result<WorkspaceClustersReport> {
        let started = Instant::now();
        let (raw_project_count, units, edges, unit_member_names) =
            self.load_unit_graph_with_members()?;
        let n = units.len();
        if n == 0 {
            return Ok(WorkspaceClustersReport {
                raw_project_count,
                coarsened_unit_count: 0,
                resolution,
                hub_threshold,
                elapsed_ms: round2(started.elapsed().as_secs_f64() * 1000.0),
                platform_hubs: Vec::new(),
                shared_libraries: None,
                clusters: Vec::new(),
                standalone_units: Vec::new(),
                boundary_edges: Vec::new(),
            });
        }

        let manual_map =
            parse_manual_cluster_overrides(&units, &unit_member_names, manual_overrides);

        // 1. Identify high-fan-in platform hubs (`inbound >= max(3, ceil(hub_threshold * n))`).
        let mut inbound_by_unit: Vec<FxHashSet<usize>> = vec![FxHashSet::default(); n];
        for e in &edges {
            inbound_by_unit[e.to_idx].insert(e.from_idx);
        }

        let mut hub_indices: FxHashSet<usize> = FxHashSet::default();
        let mut platform_hubs: Vec<PlatformHubDto> = Vec::new();
        if n >= 5 && hub_threshold > 0.0 {
            let min_in = ((hub_threshold * (n as f64)).ceil() as usize).max(3);
            for (idx, u) in units.iter().enumerate() {
                if manual_map.contains_key(&idx) {
                    continue;
                }
                let in_deg = inbound_by_unit[idx].len();
                if in_deg >= min_in
                    && ((in_deg as f64) > hub_threshold * (n as f64) || u.is_library)
                {
                    hub_indices.insert(idx);
                    platform_hubs.push(PlatformHubDto {
                        name: u.name.clone(),
                        path: u.path.clone(),
                        inbound_dependent_units: in_deg,
                        inbound_ratio: round3((in_deg as f64) / (n as f64)),
                    });
                }
            }
            platform_hubs.sort_by(|a, b| {
                b.inbound_dependent_units
                    .cmp(&a.inbound_dependent_units)
                    .then_with(|| a.name.cmp(&b.name))
            });
        }

        // 2. Run Leiden community detection on non-hub, non-manual connected components.
        let auto_indices: Vec<usize> = (0..n)
            .filter(|i| !hub_indices.contains(i) && !manual_map.contains_key(i))
            .collect();
        let mut global_to_auto: FxHashMap<usize, usize> = FxHashMap::default();
        for (local_i, &glob_i) in auto_indices.iter().enumerate() {
            global_to_auto.insert(glob_i, local_i);
        }

        let mut auto_edges: Vec<(usize, usize, f64)> = Vec::new();
        for e in &edges {
            if let (Some(&lu), Some(&lv)) = (
                global_to_auto.get(&e.from_idx),
                global_to_auto.get(&e.to_idx),
            ) {
                auto_edges.push((lu, lv, e.weight));
            }
        }

        let wccs = find_weakly_connected_components(auto_indices.len(), &auto_edges);
        let mut raw_clusters: Vec<Vec<usize>> = Vec::new();
        let mut standalone_indices: Vec<usize> = Vec::new();

        for comp in wccs {
            if comp.len() == 1 {
                standalone_indices.push(auto_indices[comp[0]]);
                continue;
            }
            let mut comp_local: FxHashMap<usize, usize> = FxHashMap::default();
            for (ci, &au) in comp.iter().enumerate() {
                comp_local.insert(au, ci);
            }
            let comp_edges: Vec<(usize, usize, f64)> = auto_edges
                .iter()
                .filter_map(|&(u, v, w)| {
                    Some((*comp_local.get(&u)?, *comp_local.get(&v)?, w))
                })
                .collect();

            let comm = detect_leiden_communities(comp.len(), &comp_edges, resolution);
            let mut by_cid: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
            for (ci, &cid) in comm.iter().enumerate() {
                by_cid
                    .entry(cid)
                    .or_default()
                    .push(auto_indices[comp[ci]]);
            }
            for grp in by_cid.into_values() {
                if grp.len() == 1 {
                    standalone_indices.push(grp[0]);
                } else {
                    raw_clusters.push(grp);
                }
            }
        }

        // Separate pure shared libraries among standalones and library platform hubs.
        let mut shared_lib_indices: Vec<usize> = Vec::new();
        let mut kept_standalones: Vec<usize> = Vec::new();
        for &h in &hub_indices {
            if units[h].is_library {
                shared_lib_indices.push(h);
            }
        }
        for idx in standalone_indices {
            if units[idx].is_library && !inbound_by_unit[idx].is_empty() {
                shared_lib_indices.push(idx);
            } else {
                kept_standalones.push(idx);
            }
        }

        // 3. Build cluster DTOs (manual + Leiden auto clusters) & unit->cluster mapping.
        let mut unit_to_cluster: FxHashMap<usize, String> = FxHashMap::default();
        let mut used_ids: FxHashSet<String> = FxHashSet::default();
        used_ids.insert("shared-libraries".to_owned());

        let mut manual_groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (&idx, cname) in &manual_map {
            manual_groups.entry(cname.clone()).or_default().push(idx);
        }

        let mut clusters: Vec<WorkspaceClusterDto> = Vec::new();
        for (cname, mut members) in manual_groups {
            members.sort_by(|&a, &b| units[a].name.cmp(&units[b].name));
            let cid = ensure_unique_slug(&cname, &mut used_ids);
            for &m in &members {
                unit_to_cluster.insert(m, cid.clone());
            }
            clusters.push(build_cluster_dto(&cid, &cname, "manual", &members, &units, &edges));
        }

        raw_clusters.sort_by(|a, b| {
            b.len()
                .cmp(&a.len())
                .then_with(|| units[a[0]].name.cmp(&units[b[0]].name))
        });
        let workspace_df = build_workspace_token_df(&units);
        let mut used_labels: FxHashSet<String> = FxHashSet::default();
        for mut members in raw_clusters {
            members.sort_by(|&a, &b| units[a].name.cmp(&units[b].name));
            let label = synthesize_cluster_label(
                &members,
                &units,
                &workspace_df,
                &used_labels,
            );
            used_labels.insert(label.to_ascii_lowercase());
            let cid = ensure_unique_slug(&label, &mut used_ids);
            for &m in &members {
                unit_to_cluster.insert(m, cid.clone());
            }
            clusters.push(build_cluster_dto(&cid, &label, "domain", &members, &units, &edges));
        }

        // Group fan-out standalone twin units (e.g. integration-service-*) into FanOutPool clusters.
        let mut stem_order: Vec<String> = Vec::new();
        let mut stem_buckets: FxHashMap<String, (String, bool, Vec<usize>)> = FxHashMap::default();
        let mut ungrouped_standalones: Vec<usize> = Vec::new();
        for idx in kept_standalones {
            let (stem, is_conn) = extract_unit_stem(&units[idx].name);
            if !stem.is_empty() {
                let key = stem.to_ascii_lowercase();
                let entry = stem_buckets.entry(key.clone()).or_insert_with(|| {
                    stem_order.push(key);
                    (stem, is_conn, Vec::new())
                });
                if is_conn {
                    entry.1 = true;
                }
                entry.2.push(idx);
            } else {
                ungrouped_standalones.push(idx);
            }
        }

        let mut fan_out_pools: Vec<(String, Vec<usize>)> = Vec::new();
        for key in stem_order {
            if let Some((stem, is_conn, members)) = stem_buckets.remove(&key) {
                let min_req = if is_conn { 2 } else { 3 };
                if members.len() >= min_req {
                    fan_out_pools.push((stem, members));
                } else {
                    ungrouped_standalones.extend(members);
                }
            }
        }
        fan_out_pools.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
        for (stem, mut members) in fan_out_pools {
            members.sort_by(|&a, &b| units[a].name.cmp(&units[b].name));
            let cid = ensure_unique_slug(&stem, &mut used_ids);
            for &m in &members {
                unit_to_cluster.insert(m, cid.clone());
            }
            clusters.push(build_cluster_dto(
                &cid,
                &stem,
                "fanout-pool",
                &members,
                &units,
                &edges,
            ));
        }

        let shared_libraries = if !shared_lib_indices.is_empty() {
            shared_lib_indices.sort_by(|&a, &b| units[a].name.cmp(&units[b].name));
            for &m in &shared_lib_indices {
                unit_to_cluster.insert(m, "shared-libraries".to_owned());
            }
            Some(build_cluster_dto(
                "shared-libraries",
                "Shared Libraries",
                "shared-libraries",
                &shared_lib_indices,
                &units,
                &edges,
            ))
        } else {
            None
        };

        for &h in &hub_indices {
            if !units[h].is_library {
                unit_to_cluster.insert(h, "platform-hubs".to_owned());
            }
        }

        // 4. Aggregate cross-cluster boundary edges.
        let mut boundary_map: BTreeMap<(String, String), (f64, usize)> = BTreeMap::new();
        for e in &edges {
            if let (Some(ca), Some(cb)) = (
                unit_to_cluster.get(&e.from_idx),
                unit_to_cluster.get(&e.to_idx),
            ) && ca != cb
            {
                let entry = boundary_map
                    .entry((ca.clone(), cb.clone()))
                    .or_insert((0.0, 0));
                entry.0 += e.weight;
                entry.1 += 1;
            }
        }
        let mut boundary_edges: Vec<ClusterBoundaryEdgeDto> = boundary_map
            .into_iter()
            .map(|((fc, tc), (w, cnt))| ClusterBoundaryEdgeDto {
                from_cluster: fc,
                to_cluster: tc,
                weight: round2(w),
                edge_count: cnt,
            })
            .collect();
        boundary_edges.sort_by(|a, b| b.weight.total_cmp(&a.weight));

        if let Some(cf) = cluster_filter.map(str::trim).filter(|s| !s.is_empty()) {
            let needle = cf.to_ascii_lowercase();
            clusters.retain(|c| {
                c.id.to_ascii_lowercase().contains(&needle)
                    || c.name.to_ascii_lowercase().contains(&needle)
            });
        }

        let mut standalone_units: Vec<String> = ungrouped_standalones
            .into_iter()
            .map(|i| units[i].name.clone())
            .collect();
        standalone_units.sort();

        Ok(WorkspaceClustersReport {
            raw_project_count,
            coarsened_unit_count: n,
            resolution,
            hub_threshold,
            elapsed_ms: round2(started.elapsed().as_secs_f64() * 1000.0),
            platform_hubs,
            shared_libraries,
            clusters,
            standalone_units,
            boundary_edges,
        })
    }

    /// Personalized PageRank (`alpha = 0.85`) neighborhood slice around `seeds`.
    pub fn slice_workspace_subgraph(
        &self,
        seeds: &[String],
        max_units: usize,
        alpha: f64,
    ) -> Result<WorkspaceSliceReport> {
        let started = Instant::now();
        let (_, units, edges, _) = self.load_unit_graph_with_members()?;
        let n = units.len();
        let clamped_max = max_units.max(1);
        let clamped_alpha = alpha.clamp(0.1, 0.99);

        let seed_indices = resolve_seed_indices(&units, seeds);
        if n == 0 || seed_indices.is_empty() {
            return Ok(WorkspaceSliceReport {
                mode: "ppr_slice".to_owned(),
                requested_seeds: seeds.to_vec(),
                resolved_seed_units: Vec::new(),
                max_units: clamped_max,
                alpha: clamped_alpha,
                elapsed_ms: round2(started.elapsed().as_secs_f64() * 1000.0),
                selected_units: Vec::new(),
            });
        }

        let mut adj: Vec<BTreeMap<usize, f64>> = vec![BTreeMap::new(); n];
        let mut reasons_map: FxHashMap<(usize, usize), Vec<String>> = FxHashMap::default();
        for e in &edges {
            *adj[e.from_idx].entry(e.to_idx).or_insert(0.0) += e.weight;
            *adj[e.to_idx].entry(e.from_idx).or_insert(0.0) += e.weight * 0.7;
            let key = if e.from_idx < e.to_idx {
                (e.from_idx, e.to_idx)
            } else {
                (e.to_idx, e.from_idx)
            };
            let list = reasons_map.entry(key).or_default();
            if list.len() < 4 && !list.contains(&e.reason) {
                list.push(e.reason.clone());
            }
        }

        let scores = run_personalized_pagerank(n, &adj, &seed_indices, clamped_alpha);
        let hop_dist = compute_hop_distances(n, &adj, &seed_indices);
        let seed_set: FxHashSet<usize> = seed_indices.iter().copied().collect();

        let mut candidates: Vec<usize> = (0..n)
            .filter(|&i| {
                seed_set.contains(&i) || (scores[i] > 1e-6 && hop_dist[i] < usize::MAX)
            })
            .collect();
        candidates.sort_by(|&a, &b| {
            seed_set
                .contains(&b)
                .cmp(&seed_set.contains(&a))
                .then_with(|| scores[b].total_cmp(&scores[a]))
                .then_with(|| hop_dist[a].cmp(&hop_dist[b]))
                .then_with(|| units[a].name.cmp(&units[b].name))
        });
        candidates.truncate(clamped_max.max(seed_set.len()));
        let selected_set: FxHashSet<usize> = candidates.iter().copied().collect();

        let selected_units = candidates
            .into_iter()
            .map(|idx| {
                let mut conn_reasons = Vec::new();
                if !seed_set.contains(&idx) {
                    for &other in &selected_set {
                        if other == idx {
                            continue;
                        }
                        let key = if idx < other {
                            (idx, other)
                        } else {
                            (other, idx)
                        };
                        if let Some(rs) = reasons_map.get(&key) {
                            for r in rs {
                                if conn_reasons.len() < 4 && !conn_reasons.contains(r) {
                                    conn_reasons.push(r.clone());
                                }
                            }
                        }
                    }
                }
                SlicedUnitDto {
                    name: units[idx].name.clone(),
                    path: units[idx].path.clone(),
                    score: (scores[idx] * 1_000_000.0).round() / 1_000_000.0,
                    is_seed: seed_set.contains(&idx),
                    hop_distance: if hop_dist[idx] == usize::MAX {
                        -1
                    } else {
                        hop_dist[idx] as i32
                    },
                    connection_reasons: conn_reasons,
                }
            })
            .collect();

        Ok(WorkspaceSliceReport {
            mode: "ppr_slice".to_owned(),
            requested_seeds: seeds.to_vec(),
            resolved_seed_units: seed_indices
                .into_iter()
                .map(|i| units[i].name.clone())
                .collect(),
            max_units: clamped_max,
            alpha: clamped_alpha,
            elapsed_ms: round2(started.elapsed().as_secs_f64() * 1000.0),
            selected_units,
        })
    }

    #[allow(clippy::type_complexity)]
    fn load_unit_graph_with_members(
        &self,
    ) -> Result<(usize, Vec<ClusterUnitDto>, Vec<WeightedPair>, Vec<Vec<String>>)> {
        struct RawClusterProj {
            nid: i64,
            id: String,
            name: String,
            language: String,
            path: String,
            is_library: bool,
        }

        // Load Project nodes + ProjectRole BELONGS_TO mappings when available so we get
        // accurate repo paths, non-test/non-aggregator filtering, and library role labels.
        let role_map_q = "MATCH (r)-[:BELONGS_TO]->(p:Project) \
                          WHERE r:Service OR r:App OR r:Library OR r:SharedLibrary \
                             OR r:Worker OR r:CliTool OR r:TestSuite OR r:Test \
                          RETURN r.nid, r.id, p.nid, labels(r)[0]";
        let mut role_nid_to_proj_nid: FxHashMap<i64, i64> = FxHashMap::default();
        let mut proj_nid_to_role: FxHashMap<i64, (String, String)> = FxHashMap::default();
        if let Ok(rm) = self.store.execute_cypher(role_map_q, &BTreeMap::new()) {
            for row in &rm.rows {
                let rnid = val_i64(&row[0]);
                let rid = val_str(&row[1]).to_owned();
                let pnid = val_i64(&row[2]);
                let rlbl = val_str(&row[3]).to_owned();
                if rnid > 0 && pnid > 0 {
                    role_nid_to_proj_nid.insert(rnid, pnid);
                    proj_nid_to_role.entry(pnid).or_insert((rid, rlbl));
                }
            }
        }

        let proj_q = "MATCH (p:Project) \
                      RETURN p.nid, p.id, coalesce(p.name, ''), \
                             coalesce(p.project_type, p.language, ''), \
                             coalesce(p.path, p.file_path, ''), \
                             coalesce(p.is_test, false), \
                             coalesce(p.is_aggregator, false), \
                             coalesce(p.role, ''), \
                             coalesce(p.is_library, false)";
        let proj_res = self.store.execute_cypher(proj_q, &BTreeMap::new())?;

        if !proj_res.is_empty() {
            let mut raw_projects: Vec<RawClusterProj> = Vec::with_capacity(proj_res.len());
            for row in &proj_res.rows {
                let nid = val_i64(&row[0]);
                let id = val_str(&row[1]);
                let name = val_str(&row[2]);
                let language = val_str(&row[3]);
                let path = normalize_slashes(val_str(&row[4])).trim_matches('/').to_owned();
                let is_test_flag = val_bool(&row[5]);
                let is_aggregator = val_bool(&row[6]);
                let prop_role = val_str(&row[7]);
                let prop_is_lib = val_bool(&row[8]);
                if name.is_empty() || is_aggregator {
                    continue;
                }
                let lower_name = name.to_ascii_lowercase();
                let (role_id, role_lbl) = proj_nid_to_role
                    .get(&nid)
                    .map(|(a, b)| (a.as_str(), b.as_str()))
                    .unwrap_or(("", ""));
                let is_test_role = |lbl: &str| {
                    matches!(
                        NodeKind::from_label(lbl),
                        Some(NodeKind::Test | NodeKind::TestSuite)
                    )
                };
                if is_test_flag || is_test_role(role_lbl) || is_test_role(prop_role) {
                    continue;
                }
                let is_lib_role = |lbl: &str| {
                    matches!(
                        NodeKind::from_label(lbl),
                        Some(NodeKind::Library | NodeKind::SharedLibrary)
                    )
                };
                let is_library = prop_is_lib
                    || role_id.contains(":lib:")
                    || is_lib_role(role_lbl)
                    || is_lib_role(prop_role)
                    || is_library_unit_candidate(id, &lower_name, &path);
                raw_projects.push(RawClusterProj {
                    nid,
                    id: id.to_owned(),
                    name: name.to_owned(),
                    language: language.to_owned(),
                    path,
                    is_library,
                });
            }

            let raw_project_count = raw_projects.len();
            let git_repo_count: usize = self
                .store
                .execute_cypher("MATCH (g:GitSettings) RETURN count(g)", &BTreeMap::new())
                .ok()
                .and_then(|r| r.rows.first().map(|row| val_i64(&row[0]).max(0) as usize))
                .unwrap_or(0);
            let distinct_non_bucket_top: usize = raw_projects
                .iter()
                .map(|p| extract_first_segment(&p.path))
                .filter(|seg| !seg.is_empty() && !is_monorepo_bucket_folder(seg))
                .map(str::to_ascii_lowercase)
                .collect::<FxHashSet<_>>()
                .len();
            let group_by_repo = git_repo_count >= 2
                || (git_repo_count == 0
                    && distinct_non_bucket_top >= 3
                    && distinct_non_bucket_top.saturating_mul(2) >= raw_project_count);

            let mut unit_order: Vec<String> = Vec::new();
            let mut grouped: FxHashMap<String, (String, Vec<RawClusterProj>)> =
                FxHashMap::default();
            for p in raw_projects {
                let top = extract_first_segment(&p.path);
                let unit_key = if group_by_repo && !top.is_empty() && !is_monorepo_bucket_folder(top)
                {
                    format!("repo:{}", top.to_ascii_lowercase())
                } else {
                    format!("proj:{}", p.id.to_ascii_lowercase())
                };
                let entry = grouped.entry(unit_key.clone()).or_insert_with(|| {
                    unit_order.push(unit_key);
                    let display = if group_by_repo
                        && !top.is_empty()
                        && !is_monorepo_bucket_folder(top)
                    {
                        top.to_owned()
                    } else {
                        p.name.clone()
                    };
                    (display, Vec::new())
                });
                entry.1.push(p);
            }

            let mut units: Vec<ClusterUnitDto> = Vec::with_capacity(unit_order.len());
            let mut unit_members: Vec<Vec<String>> = Vec::with_capacity(unit_order.len());
            let mut nid_to_idx: FxHashMap<i64, usize> = FxHashMap::default();

            for ukey in unit_order {
                if let Some((unit_name, members)) = grouped.remove(&ukey) {
                    let idx = units.len();
                    let is_library = !members.is_empty() && members.iter().all(|m| m.is_library);
                    let unit_path = if ukey.starts_with("repo:") {
                        unit_name.clone()
                    } else {
                        members
                            .iter()
                            .min_by_key(|m| m.path.len())
                            .map(|m| m.path.clone())
                            .unwrap_or_default()
                    };
                    let language = members
                        .iter()
                        .map(|m| m.language.as_str())
                        .find(|l| !l.is_empty())
                        .unwrap_or("")
                        .to_owned();
                    let mut aliases: Vec<String> = Vec::with_capacity(members.len() * 2 + 1);
                    aliases.push(unit_name.clone());
                    for m in &members {
                        nid_to_idx.insert(m.nid, idx);
                        aliases.push(m.name.clone());
                        aliases.push(m.id.clone());
                    }
                    units.push(ClusterUnitDto {
                        id: ukey,
                        name: unit_name,
                        path: unit_path,
                        language,
                        is_library,
                    });
                    unit_members.push(aliases);
                }
            }

            for (rnid, pnid) in role_nid_to_proj_nid {
                if let Some(&idx) = nid_to_idx.get(&pnid) {
                    nid_to_idx.entry(rnid).or_insert(idx);
                }
            }

            let edges = self.load_weighted_unit_edges_combined(&units, &nid_to_idx)?;
            return Ok((raw_project_count, units, edges, unit_members));
        }

        // Fallback when only ProjectRole nodes exist in the database (excluding Test/TestSuite roles).
        const NON_TEST_ROLE_KINDS: &[NodeKind] = &[
            NodeKind::Service,
            NodeKind::App,
            NodeKind::Library,
            NodeKind::SharedLibrary,
            NodeKind::Worker,
            NodeKind::CliTool,
        ];
        let role_res = self.store.query_projects_by_kinds(NON_TEST_ROLE_KINDS)?;
        let raw_project_count = role_res.len();
        let mut units: Vec<ClusterUnitDto> = Vec::with_capacity(raw_project_count);
        let mut unit_members: Vec<Vec<String>> = Vec::with_capacity(raw_project_count);
        let mut nid_to_idx: FxHashMap<i64, usize> = FxHashMap::default();
        for row in &role_res.rows {
            let (nid, unit) = parse_cluster_unit_row(row);
            let idx = units.len();
            nid_to_idx.insert(nid, idx);
            unit_members.push(vec![unit.name.clone(), unit.id.clone()]);
            units.push(unit);
        }
        let edges = self.load_weighted_unit_edges(PROJECT_ROLE_KINDS, &units, &nid_to_idx)?;
        Ok((raw_project_count, units, edges, unit_members))
    }

    fn load_weighted_unit_edges_combined(
        &self,
        units: &[ClusterUnitDto],
        nid_to_idx: &FxHashMap<i64, usize>,
    ) -> Result<Vec<WeightedPair>> {
        let mut pair_weights: BTreeMap<(usize, usize), (f64, String)> = BTreeMap::new();
        for (rel, weight, tag) in [
            (RelationshipKind::DependsOn, 1.0, "depends_on"),
            (RelationshipKind::ServiceCall, 2.5, "service_call"),
        ] {
            let mut seen_unit_pairs: FxHashSet<(usize, usize)> = FxHashSet::default();
            for kinds in [&[NodeKind::Project][..], PROJECT_ROLE_KINDS] {
                let dep_res = self.store.query_edges_between_kinds(rel, kinds)?;
                for row in &dep_res.rows {
                    let fnid = val_i64(&row[0]);
                    let tnid = val_i64(&row[1]);
                    if let (Some(&u), Some(&v)) = (nid_to_idx.get(&fnid), nid_to_idx.get(&tnid))
                        && u != v
                        && seen_unit_pairs.insert((u, v))
                    {
                        let reason = format!("{} -> {} ({tag})", units[u].name, units[v].name);
                        let entry = pair_weights.entry((u, v)).or_insert((0.0, reason));
                        entry.0 += weight;
                    }
                }
            }
        }

        Ok(pair_weights
            .into_iter()
            .map(|((from_idx, to_idx), (weight, reason))| WeightedPair {
                from_idx,
                to_idx,
                weight,
                reason,
            })
            .collect())
    }

    fn load_weighted_unit_edges(
        &self,
        active_kinds: &[NodeKind],
        units: &[ClusterUnitDto],
        nid_to_idx: &FxHashMap<i64, usize>,
    ) -> Result<Vec<WeightedPair>> {
        let mut pair_weights: BTreeMap<(usize, usize), (f64, String)> = BTreeMap::new();
        for (rel, weight, tag) in [
            (RelationshipKind::DependsOn, 1.0, "depends_on"),
            (RelationshipKind::ServiceCall, 2.5, "service_call"),
        ] {
            let dep_res = self.store.query_edges_between_kinds(rel, active_kinds)?;
            for row in &dep_res.rows {
                let fnid = val_i64(&row[0]);
                let tnid = val_i64(&row[1]);
                if let (Some(&u), Some(&v)) = (nid_to_idx.get(&fnid), nid_to_idx.get(&tnid))
                    && u != v
                {
                    let reason = format!("{} -> {} ({tag})", units[u].name, units[v].name);
                    let entry = pair_weights.entry((u, v)).or_insert((0.0, reason));
                    entry.0 += weight;
                }
            }
        }

        Ok(pair_weights
            .into_iter()
            .map(|((from_idx, to_idx), (weight, reason))| WeightedPair {
                from_idx,
                to_idx,
                weight,
                reason,
            })
            .collect())
    }
}

fn parse_cluster_unit_row(row: &[serde_json::Value]) -> (i64, ClusterUnitDto) {
    let nid = val_i64(&row[0]);
    let id = val_str(&row[1]);
    let name = val_str(&row[2]);
    let lang = val_str(&row[3]);
    let path = normalize_slashes(val_str(&row[4])).into_owned();
    let lower_name = name.to_ascii_lowercase();
    let is_lib = is_library_unit_candidate(id, &lower_name, &path);
    (
        nid,
        ClusterUnitDto {
            id: id.to_owned(),
            name: name.to_owned(),
            path,
            language: lang.to_owned(),
            is_library: is_lib,
        },
    )
}

fn is_library_unit_candidate(id: &str, _lower_name: &str, path: &str) -> bool {
    id.contains(":lib:") || path.starts_with("libs/") || path.starts_with("packages/")
}

fn build_cluster_dto(
    id: &str,
    name: &str,
    kind: &str,
    member_indices: &[usize],
    units: &[ClusterUnitDto],
    edges: &[WeightedPair],
) -> WorkspaceClusterDto {
    let set: FxHashSet<usize> = member_indices.iter().copied().collect();
    let internal_weight: f64 = edges
        .iter()
        .filter(|e| set.contains(&e.from_idx) && set.contains(&e.to_idx))
        .map(|e| e.weight)
        .sum();
    WorkspaceClusterDto {
        id: id.to_owned(),
        name: name.to_owned(),
        kind: kind.to_owned(),
        unit_count: member_indices.len(),
        internal_weight: round2(internal_weight),
        members: member_indices
            .iter()
            .map(|&i| units[i].name.clone())
            .collect(),
    }
}

fn unit_label_tokens(u: &ClusterUnitDto) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    for part in u
        .name
        .split(['-', '_', '.', '/'])
        .chain(u.path.split('/'))
    {
        let clean = part.trim().to_ascii_lowercase();
        if clean.len() >= 3
            && !clean.chars().all(|c| c.is_ascii_digit())
            && !is_generic_cluster_token(&clean)
        {
            seen.insert(clean);
        }
    }
    seen
}

fn build_workspace_token_df(units: &[ClusterUnitDto]) -> FxHashMap<String, usize> {
    let mut df: FxHashMap<String, usize> = FxHashMap::default();
    for u in units {
        for tok in unit_label_tokens(u) {
            *df.entry(tok).or_insert(0) += 1;
        }
    }
    df
}

fn synthesize_cluster_label(
    member_indices: &[usize],
    units: &[ClusterUnitDto],
    workspace_df: &FxHashMap<String, usize>,
    used_labels: &FxHashSet<String>,
) -> String {
    let total_units = units.len().max(1) as f64;
    let member_count = member_indices.len().max(1);
    let mut token_counts: BTreeMap<String, usize> = BTreeMap::new();
    for &idx in member_indices {
        for tok in unit_label_tokens(&units[idx]) {
            *token_counts.entry(tok).or_insert(0) += 1;
        }
    }

    // Score tokens by TF-IDF, suppressing workspace-ubiquitous prefixes (appearing in >= 45%
    // of all units when the workspace has >= 4 units) so clusters never collapse to `plat`, `plat`, `plat`.
    let mut scored: Vec<(String, f64, usize)> = token_counts
        .into_iter()
        .filter_map(|(tok, tf)| {
            let df = workspace_df.get(&tok).copied().unwrap_or(tf).max(1);
            let is_ubiquitous = units.len() >= 4 && (df as f64 / total_units) >= 0.45 && df > member_count;
            if is_ubiquitous {
                return None;
            }
            let idf = (1.0 + total_units / (df as f64)).ln();
            let score = (tf as f64) * idf;
            Some((tok, score, tf))
        })
        .collect();
    scored.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| a.0.cmp(&b.0))
    });

    if let Some((first, first_score, _)) = scored.first() {
        // Combine top-2 distinctive tokens when the second token is meaningful or needed for uniqueness.
        if let Some((second, second_score, _)) = scored.get(1)
            && (*second_score >= *first_score * 0.6 || used_labels.contains(first.as_str()))
        {
            let combined = format!("{first}-{second}");
            if !used_labels.contains(&combined) {
                return combined;
            }
        }
        if !used_labels.contains(first.as_str()) {
            return first.clone();
        }
        for (other, _, _) in scored.iter().skip(1) {
            let cand = format!("{first}-{other}");
            if !used_labels.contains(&cand) {
                return cand;
            }
        }
        return first.clone();
    }

    units[member_indices[0]].name.clone()
}

const GENERIC_DIR_TOKENS: &[&str] = &[
    "src", "app", "apps", "lib", "libs", "pkg", "packages", "crates",
];
const GENERIC_ROLE_TOKENS: &[&str] = &[
    "service", "services", "api", "web", "core", "common", "shared",
];

fn is_generic_cluster_token(tok: &str) -> bool {
    GENERIC_DIR_TOKENS.contains(&tok) || GENERIC_ROLE_TOKENS.contains(&tok)
}

fn ensure_unique_slug(raw: &str, used: &mut FxHashSet<String>) -> String {
    let base: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_owned();
    let stem = if base.is_empty() {
        "cluster".to_owned()
    } else {
        base
    };
    if used.insert(stem.clone()) {
        return stem;
    }
    for n in 2..1000 {
        let cand = format!("{stem}-{n}");
        if used.insert(cand.clone()) {
            return cand;
        }
    }
    stem
}

#[derive(serde::Deserialize)]
struct ClusterVocabulary {
    monorepo_bucket_folders: Vec<String>,
    connector_stem_keywords: Vec<String>,
    stop_domain_tokens: Vec<String>,
}

fn cluster_vocabulary() -> &'static ClusterVocabulary {
    static VOCAB: std::sync::OnceLock<ClusterVocabulary> = std::sync::OnceLock::new();
    VOCAB.get_or_init(|| {
        serde_json::from_str(include_str!("clusters_defaults.json")).unwrap_or(ClusterVocabulary {
            monorepo_bucket_folders: Vec::new(),
            connector_stem_keywords: Vec::new(),
            stop_domain_tokens: Vec::new(),
        })
    })
}

fn extract_first_segment(path: &str) -> &str {
    path.trim_matches('/')
        .split('/')
        .find(|s| !s.is_empty())
        .unwrap_or("")
}

fn is_monorepo_bucket_folder(seg: &str) -> bool {
    cluster_vocabulary()
        .monorepo_bucket_folders
        .iter()
        .any(|b| b.eq_ignore_ascii_case(seg))
}

fn extract_unit_stem(unit_name: &str) -> (String, bool) {
    if unit_name.trim().is_empty() {
        return (String::new(), false);
    }
    let vocab = cluster_vocabulary();
    let parts: Vec<&str> = unit_name
        .split(['-', '_', '.'])
        .filter(|s| !s.is_empty())
        .collect();
    let is_conn = parts.iter().any(|p| {
        vocab
            .connector_stem_keywords
            .iter()
            .any(|kw| kw.eq_ignore_ascii_case(p))
    });
    if parts.len() >= 3 {
        let p0 = parts[0].to_ascii_lowercase();
        let p1 = parts[1].to_ascii_lowercase();
        let p0_conn = vocab.connector_stem_keywords.iter().any(|k| k == &p0);
        let p1_conn = vocab.connector_stem_keywords.iter().any(|k| k == &p1);
        let p1_stop = vocab.stop_domain_tokens.iter().any(|k| k == &p1);
        if p0_conn || p1_conn || !p1_stop {
            return (format!("{p0}-{p1}"), is_conn);
        }
    }
    if parts.len() >= 2 {
        let p0 = parts[0].to_ascii_lowercase();
        if vocab.connector_stem_keywords.iter().any(|k| k == &p0) {
            return (p0, is_conn);
        }
        if !vocab.stop_domain_tokens.iter().any(|k| k == &p0) && p0.len() >= 3 && parts.len() >= 3 {
            return (p0, is_conn);
        }
    }
    (String::new(), is_conn)
}

fn parse_manual_cluster_overrides(
    units: &[ClusterUnitDto],
    unit_members: &[Vec<String>],
    cfg_opt: Option<&Value>,
) -> FxHashMap<usize, String> {
    let mut map = FxHashMap::default();
    let Some(cfg) = cfg_opt else {
        return map;
    };
    let mut by_name: FxHashMap<String, String> = FxHashMap::default();
    let arr_opt = cfg
        .as_array()
        .or_else(|| cfg.get("clusters").and_then(Value::as_array));
    if let Some(arr) = arr_opt {
        for item in arr {
            if let (Some(cname), Some(members)) = (
                item.get("name").and_then(Value::as_str),
                item.get("members").and_then(Value::as_array),
            ) {
                for m in members.iter().filter_map(Value::as_str) {
                    by_name.insert(m.trim().to_ascii_lowercase(), cname.trim().to_owned());
                }
            }
        }
    }
    if let Some(ovrs) = cfg.get("overrides").and_then(Value::as_object) {
        for (k, v) in ovrs {
            let target = v
                .get("cluster")
                .and_then(Value::as_str)
                .or_else(|| v.as_str());
            if let Some(cname) = target {
                by_name.insert(k.trim().to_ascii_lowercase(), cname.trim().to_owned());
            }
        }
    }
    for (idx, u) in units.iter().enumerate() {
        let matched = by_name
            .get(&u.name.to_ascii_lowercase())
            .or_else(|| by_name.get(&u.id.to_ascii_lowercase()))
            .or_else(|| by_name.get(&u.path.to_ascii_lowercase()))
            .or_else(|| {
                unit_members
                    .get(idx)
                    .and_then(|ms| ms.iter().find_map(|m| by_name.get(&m.to_ascii_lowercase())))
            });
        if let Some(c) = matched {
            map.insert(idx, c.clone());
        }
    }
    map
}

fn resolve_seed_indices(units: &[ClusterUnitDto], seeds: &[String]) -> Vec<usize> {
    let mut out = Vec::new();
    for raw in seeds {
        let s = raw.trim();
        if s.is_empty() {
            continue;
        }
        let lower = s.to_ascii_lowercase();
        if let Some(exact) = units.iter().position(|u| {
            u.name.eq_ignore_ascii_case(s)
                || u.path.eq_ignore_ascii_case(s.trim_matches('/'))
        }) {
            if !out.contains(&exact) {
                out.push(exact);
            }
            continue;
        }
        for (idx, u) in units.iter().enumerate() {
            if (u.name.to_ascii_lowercase().contains(&lower)
                || u.path.to_ascii_lowercase().contains(&lower))
                && !out.contains(&idx)
            {
                out.push(idx);
            }
        }
    }
    out
}

#[inline]
fn round2(v: f64) -> f64 {
    let r = (v * 100.0).round() / 100.0;
    if r == 0.0 { 0.0 } else { r }
}

#[inline]
fn round3(v: f64) -> f64 {
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}

#[cfg(test)]
mod label_tests {
    use super::*;

    fn unit(name: &str) -> ClusterUnitDto {
        ClusterUnitDto {
            id: format!("proj:{name}"),
            name: name.to_owned(),
            path: format!("packages/{name}"),
            language: "typescript".to_owned(),
            is_library: false,
        }
    }

    #[test]
    fn tfidf_cluster_labels_suppress_ubiquitous_workspace_prefix() {
        let units = vec![
            unit("plat-lui-portal-shell"),
            unit("plat-lui-portal-nav"),
            unit("plat-lui-portal-auth"),
            unit("plat-lui-dashboard-grid"),
            unit("plat-lui-dashboard-cards"),
            unit("plat-lui-dashboard-widgets"),
            unit("plat-lui-billing-invoice"),
            unit("plat-lui-billing-ledger"),
            unit("plat-lui-billing-payouts"),
        ];
        let df = build_workspace_token_df(&units);
        let mut used = FxHashSet::default();
        let l1 = synthesize_cluster_label(&[0, 1, 2], &units, &df, &used);
        used.insert(l1.to_ascii_lowercase());
        let l2 = synthesize_cluster_label(&[3, 4, 5], &units, &df, &used);
        used.insert(l2.to_ascii_lowercase());
        let l3 = synthesize_cluster_label(&[6, 7, 8], &units, &df, &used);

        assert_ne!(l1, "plat");
        assert_ne!(l2, "plat");
        assert_ne!(l3, "plat");
        assert!(l1.contains("portal"), "expected portal in '{l1}'");
        assert!(l2.contains("dashboard"), "expected dashboard in '{l2}'");
        assert!(l3.contains("billing"), "expected billing in '{l3}'");
        assert_ne!(l1, l2);
        assert_ne!(l2, l3);
        assert_ne!(l1, l3);
    }
}
