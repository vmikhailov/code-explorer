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
use crate::service::{AnalysisService, val_i64, val_str};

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
        let (raw_project_count, units, edges) = self.load_unit_graph()?;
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

        let manual_map = parse_manual_cluster_overrides(&units, manual_overrides);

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
        for mut members in raw_clusters {
            members.sort_by(|&a, &b| units[a].name.cmp(&units[b].name));
            let label = synthesize_cluster_label(&members, &units);
            let cid = ensure_unique_slug(&label, &mut used_ids);
            for &m in &members {
                unit_to_cluster.insert(m, cid.clone());
            }
            clusters.push(build_cluster_dto(&cid, &label, "domain", &members, &units, &edges));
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

        let mut standalone_units: Vec<String> = kept_standalones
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
        let (_, units, edges) = self.load_unit_graph()?;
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

    fn load_unit_graph(&self) -> Result<(usize, Vec<ClusterUnitDto>, Vec<WeightedPair>)> {
        let role_res = self.store.query_projects_by_kinds(PROJECT_ROLE_KINDS)?;
        let mut library_names: FxHashSet<String> = FxHashSet::default();
        for row in &role_res.rows {
            let id = val_str(&row[1]);
            let name = val_str(&row[2]);
            if id.contains(":lib:") && !name.is_empty() {
                library_names.insert(name.to_ascii_lowercase());
            }
        }

        let (role_raw, role_units, role_edges) =
            self.build_units_and_edges(PROJECT_ROLE_KINDS, &role_res, &library_names)?;
        if !role_units.is_empty() && !role_edges.is_empty() {
            return Ok((role_raw, role_units, role_edges));
        }

        let proj_res = self.store.query_projects_by_kinds(&[NodeKind::Project])?;
        let (proj_raw, proj_units, proj_edges) =
            self.build_units_and_edges(&[NodeKind::Project], &proj_res, &library_names)?;
        if !proj_edges.is_empty() || role_units.is_empty() {
            Ok((proj_raw, proj_units, proj_edges))
        } else {
            Ok((role_raw, role_units, role_edges))
        }
    }

    fn build_units_and_edges(
        &self,
        active_kinds: &[NodeKind],
        proj_res: &ce_storage::QueryResult,
        library_names: &FxHashSet<String>,
    ) -> Result<(usize, Vec<ClusterUnitDto>, Vec<WeightedPair>)> {
        let raw_project_count = proj_res.len();
        let mut units: Vec<ClusterUnitDto> = Vec::with_capacity(raw_project_count);
        let mut nid_to_idx: FxHashMap<i64, usize> = FxHashMap::default();
        for row in &proj_res.rows {
            if let Some((nid, mut unit)) = parse_cluster_unit_row(row) {
                if !unit.is_library && library_names.contains(&unit.name.to_ascii_lowercase()) {
                    unit.is_library = true;
                }
                let idx = units.len();
                nid_to_idx.insert(nid, idx);
                units.push(unit);
            }
        }

        let edges = self.load_weighted_unit_edges(active_kinds, &units, &nid_to_idx)?;
        Ok((raw_project_count, units, edges))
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

fn parse_cluster_unit_row(row: &[serde_json::Value]) -> Option<(i64, ClusterUnitDto)> {
    let nid = val_i64(&row[0]);
    let id = val_str(&row[1]);
    let name = val_str(&row[2]);
    let lang = val_str(&row[3]);
    let path = normalize_slashes(val_str(&row[4])).into_owned();
    let lower_name = name.to_ascii_lowercase();
    if lower_name.contains("test") {
        return None;
    }
    let is_lib = is_library_unit_candidate(id, &lower_name, &path);
    Some((
        nid,
        ClusterUnitDto {
            id: id.to_owned(),
            name: name.to_owned(),
            path,
            language: lang.to_owned(),
            is_library: is_lib,
        },
    ))
}

fn is_library_unit_candidate(id: &str, lower_name: &str, path: &str) -> bool {
    id.contains(":lib:")
        || lower_name.ends_with(".common")
        || lower_name.contains("shared")
        || path.starts_with("libs/")
        || path.starts_with("packages/")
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

fn synthesize_cluster_label(member_indices: &[usize], units: &[ClusterUnitDto]) -> String {
    let mut token_counts: BTreeMap<String, usize> = BTreeMap::new();
    for &idx in member_indices {
        let mut seen_in_unit: BTreeSet<String> = BTreeSet::new();
        for part in units[idx]
            .name
            .split(['-', '_', '.', '/'])
            .chain(units[idx].path.split('/'))
        {
            let clean = part.trim().to_ascii_lowercase();
            if clean.len() >= 3 && !is_generic_cluster_token(&clean) && seen_in_unit.insert(clean.clone())
            {
                *token_counts.entry(clean).or_insert(0) += 1;
            }
        }
    }
    token_counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
        .map(|(tok, _)| tok)
        .unwrap_or_else(|| units[member_indices[0]].name.clone())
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

fn parse_manual_cluster_overrides(
    units: &[ClusterUnitDto],
    cfg_opt: Option<&Value>,
) -> FxHashMap<usize, String> {
    let mut map = FxHashMap::default();
    let Some(cfg) = cfg_opt else {
        return map;
    };
    let mut by_name: FxHashMap<String, String> = FxHashMap::default();
    if let Some(arr) = cfg.get("clusters").and_then(Value::as_array) {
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
        if let Some(c) = by_name
            .get(&u.name.to_ascii_lowercase())
            .or_else(|| by_name.get(&u.id.to_ascii_lowercase()))
        {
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
