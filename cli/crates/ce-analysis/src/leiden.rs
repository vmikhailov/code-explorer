//! Deterministic Leiden community detection (Traag, Waltman & van Eck, 2019) and
//! Personalized PageRank (`alpha = 0.85`) ported 1-to-1 from C# `LeidenCommunityDetector.cs`
//! and `WorkspaceSubgraphService.cs`.

use std::collections::{BTreeMap, VecDeque};

const MAX_HIERARCHY_LEVELS: usize = 15;
const MAX_LOCAL_MOVE_PASSES: usize = 30;
const GAIN_EPSILON: f64 = 1e-9;

/// Runs multi-level Leiden modularity optimization on an undirected weighted graph.
/// Returns normalized community IDs `0..k` for each node `0..node_count`.
pub fn detect_leiden_communities(
    node_count: usize,
    undirected_edges: &[(usize, usize, f64)],
    resolution: f64,
) -> Vec<usize> {
    if node_count == 0 {
        return Vec::new();
    }
    if node_count == 1 {
        return vec![0];
    }

    let (mut cur_adj, mut cur_self, two_m) = build_adjacency(node_count, undirected_edges);
    if two_m <= GAIN_EPSILON {
        return (0..node_count).collect();
    }

    let mut orig_to_current: Vec<usize> = (0..node_count).collect();
    let mut cur_count = node_count;

    for _ in 0..MAX_HIERARCHY_LEVELS {
        let mut partition: Vec<usize> = (0..cur_count).collect();
        let changed = move_nodes_fast(
            cur_count,
            &cur_adj,
            &cur_self,
            two_m,
            resolution,
            &mut partition,
        );
        let (norm_part, coarse_count) = normalize_community_ids(&partition);
        if !changed && coarse_count == cur_count {
            break;
        }

        let refined_raw = refine_partition(
            cur_count,
            &cur_adj,
            &cur_self,
            two_m,
            resolution,
            &norm_part,
            coarse_count,
        );
        let (refined, refined_count) = normalize_community_ids(&refined_raw);

        for slot in &mut orig_to_current {
            *slot = refined[*slot];
        }
        if refined_count == cur_count {
            break;
        }

        let (next_adj, next_self) =
            aggregate_graph(cur_count, &cur_adj, &cur_self, &refined, refined_count);
        cur_adj = next_adj;
        cur_self = next_self;
        cur_count = refined_count;
    }

    normalize_community_ids(&orig_to_current).0
}

/// Partitions `0..node_count` into weakly connected components (WCCs).
pub fn find_weakly_connected_components(
    node_count: usize,
    edges: &[(usize, usize, f64)],
) -> Vec<Vec<usize>> {
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); node_count];
    for &(u, v, w) in edges {
        if u != v && w > 0.0 && u < node_count && v < node_count {
            adj[u].push(v);
            adj[v].push(u);
        }
    }

    let mut visited = vec![false; node_count];
    let mut components = Vec::new();
    let mut queue = VecDeque::new();

    for start in 0..node_count {
        if visited[start] {
            continue;
        }
        visited[start] = true;
        let mut comp = Vec::new();
        queue.push_back(start);
        while let Some(curr) = queue.pop_front() {
            comp.push(curr);
            for &next in &adj[curr] {
                if !visited[next] {
                    visited[next] = true;
                    queue.push_back(next);
                }
            }
        }
        components.push(comp);
    }
    components
}

/// Runs power-iteration Personalized PageRank (`alpha` damping, up to 60 iterations,
/// `1e-9` L1 convergence, exact dangling-node teleportation).
pub fn run_personalized_pagerank(
    n: usize,
    adj: &[BTreeMap<usize, f64>],
    seeds: &[usize],
    alpha: f64,
) -> Vec<f64> {
    if n == 0 || seeds.is_empty() {
        return vec![0.0; n];
    }
    let out_sum: Vec<f64> = adj.iter().map(|m| m.values().sum()).collect();
    let mut teleport = vec![0.0; n];
    let inv_seeds = 1.0 / (seeds.len() as f64);
    for &s in seeds {
        if s < n {
            teleport[s] = inv_seeds;
        }
    }

    let mut scores = teleport.clone();
    let mut next = vec![0.0; n];

    for _ in 0..60 {
        next.fill(0.0);
        let mut dangling_mass = 0.0;
        for u in 0..n {
            if out_sum[u] <= 0.0 {
                dangling_mass += scores[u];
                continue;
            }
            let factor = alpha * scores[u] / out_sum[u];
            for (&v, &w) in &adj[u] {
                next[v] += factor * w;
            }
        }

        let teleport_scale = (1.0 - alpha) + alpha * dangling_mass;
        let mut diff = 0.0;
        for i in 0..n {
            next[i] += teleport_scale * teleport[i];
            diff += (next[i] - scores[i]).abs();
            scores[i] = next[i];
        }
        if diff < 1e-9 {
            break;
        }
    }

    scores
}

/// Computes shortest undirected hop distances from `seeds` (`usize::MAX` if unreachable).
pub fn compute_hop_distances(n: usize, adj: &[BTreeMap<usize, f64>], seeds: &[usize]) -> Vec<usize> {
    let mut dist = vec![usize::MAX; n];
    let mut q = VecDeque::new();
    for &s in seeds {
        if s < n && dist[s] == usize::MAX {
            dist[s] = 0;
            q.push_back(s);
        }
    }
    while let Some(u) = q.pop_front() {
        let next_d = dist[u].saturating_add(1);
        for &v in adj[u].keys() {
            if dist[v] == usize::MAX {
                dist[v] = next_d;
                q.push_back(v);
            }
        }
    }
    dist
}

type WeightedAdj = Vec<Vec<(usize, f64)>>;

fn build_adjacency(
    n: usize,
    edges: &[(usize, usize, f64)],
) -> (WeightedAdj, Vec<f64>, f64) {
    let mut maps: Vec<BTreeMap<usize, f64>> = vec![BTreeMap::new(); n];
    let mut self_loops = vec![0.0; n];
    let mut two_m = 0.0;

    for &(u, v, w) in edges {
        if w <= 0.0 || u >= n || v >= n {
            continue;
        }
        if u == v {
            self_loops[u] += 2.0 * w;
            two_m += 2.0 * w;
        } else {
            *maps[u].entry(v).or_insert(0.0) += w;
            *maps[v].entry(u).or_insert(0.0) += w;
            two_m += 2.0 * w;
        }
    }

    let adj = maps
        .into_iter()
        .map(|m| m.into_iter().collect())
        .collect();
    (adj, self_loops, two_m)
}

fn move_nodes_fast(
    n: usize,
    adj: &[Vec<(usize, f64)>],
    self_loops: &[f64],
    two_m: f64,
    resolution: f64,
    comm: &mut [usize],
) -> bool {
    let mut strength = vec![0.0; n];
    let mut comm_tot = vec![0.0; n];
    for i in 0..n {
        let k = self_loops[i] + adj[i].iter().map(|&(_, w)| w).sum::<f64>();
        strength[i] = k;
        comm_tot[comm[i]] += k;
    }

    let mut in_queue = vec![true; n];
    let mut queue: VecDeque<usize> = (0..n).collect();
    let mut any_moved = false;
    let mut neighbor_weights: BTreeMap<usize, f64> = BTreeMap::new();
    let mut passes = 0usize;
    let max_steps = n.saturating_mul(MAX_LOCAL_MOVE_PASSES);

    while let Some(u) = queue.pop_front() {
        if passes >= max_steps {
            break;
        }
        passes += 1;
        in_queue[u] = false;

        let old_comm = comm[u];
        let ku = strength[u];
        if ku <= 0.0 {
            continue;
        }

        neighbor_weights.clear();
        neighbor_weights.insert(old_comm, 0.0);
        for &(v, w) in &adj[u] {
            *neighbor_weights.entry(comm[v]).or_insert(0.0) += w;
        }

        let w_old = neighbor_weights.get(&old_comm).copied().unwrap_or(0.0);
        let tot_old_without_u = comm_tot[old_comm] - ku;
        let base_remove_delta = -w_old + resolution * ku * tot_old_without_u / two_m;

        let mut best_comm = old_comm;
        let mut best_gain = 0.0;

        for (&cand_comm, &w_cand) in &neighbor_weights {
            if cand_comm == old_comm {
                continue;
            }
            let gain = base_remove_delta + w_cand - resolution * ku * comm_tot[cand_comm] / two_m;
            if gain > best_gain + GAIN_EPSILON {
                best_gain = gain;
                best_comm = cand_comm;
            }
        }

        if best_comm != old_comm {
            comm_tot[old_comm] -= ku;
            comm_tot[best_comm] += ku;
            comm[u] = best_comm;
            any_moved = true;

            for &(v, _) in &adj[u] {
                if comm[v] != best_comm && !in_queue[v] {
                    queue.push_back(v);
                    in_queue[v] = true;
                }
            }
        }
    }

    any_moved
}

fn refine_partition(
    n: usize,
    adj: &[Vec<(usize, f64)>],
    self_loops: &[f64],
    two_m: f64,
    resolution: f64,
    coarse_comm: &[usize],
    coarse_count: usize,
) -> Vec<usize> {
    let mut refined: Vec<usize> = (0..n).collect();
    let strength: Vec<f64> = (0..n)
        .map(|i| self_loops[i] + adj[i].iter().map(|&(_, w)| w).sum::<f64>())
        .collect();

    let mut members_by_coarse: Vec<Vec<usize>> = vec![Vec::new(); coarse_count];
    for (i, &c) in coarse_comm.iter().enumerate() {
        members_by_coarse[c].push(i);
    }

    let mut sub_tot = strength.clone();
    let mut sub_size = vec![1usize; n];
    let mut cand_weights: BTreeMap<usize, f64> = BTreeMap::new();

    for (c, members) in members_by_coarse.iter().enumerate() {
        if members.len() <= 1 {
            continue;
        }
        let coarse_strength: f64 = members.iter().map(|&u| strength[u]).sum();

        for &u in members {
            if sub_size[refined[u]] != 1 {
                continue;
            }
            let ku = strength[u];
            let mut w_within = 0.0;
            cand_weights.clear();

            for &(v, w) in &adj[u] {
                if coarse_comm[v] == c {
                    w_within += w;
                    *cand_weights.entry(refined[v]).or_insert(0.0) += w;
                }
            }

            if w_within + GAIN_EPSILON < resolution * ku * (coarse_strength - ku) / two_m {
                continue;
            }

            let old_sub = refined[u];
            let mut best_sub = old_sub;
            let mut best_gain = 0.0;

            for (&cand_sub, &w_cand) in &cand_weights {
                if cand_sub == old_sub {
                    continue;
                }
                let gain = w_cand - resolution * ku * sub_tot[cand_sub] / two_m;
                if gain > best_gain + GAIN_EPSILON {
                    best_gain = gain;
                    best_sub = cand_sub;
                }
            }

            if best_sub != old_sub {
                sub_size[old_sub] -= 1;
                sub_size[best_sub] += 1;
                sub_tot[old_sub] -= ku;
                sub_tot[best_sub] += ku;
                refined[u] = best_sub;
            }
        }
    }

    refined
}

fn aggregate_graph(
    n: usize,
    adj: &[Vec<(usize, f64)>],
    self_loops: &[f64],
    comm: &[usize],
    new_count: usize,
) -> (WeightedAdj, Vec<f64>) {
    let mut next_maps: Vec<BTreeMap<usize, f64>> = vec![BTreeMap::new(); new_count];
    let mut next_self = vec![0.0; new_count];

    for u in 0..n {
        let cu = comm[u];
        next_self[cu] += self_loops[u];
        for &(v, w) in &adj[u] {
            let cv = comm[v];
            if cu == cv {
                next_self[cu] += w;
            } else {
                *next_maps[cu].entry(cv).or_insert(0.0) += w;
            }
        }
    }

    let next_adj = next_maps
        .into_iter()
        .map(|m| m.into_iter().collect())
        .collect();
    (next_adj, next_self)
}

fn normalize_community_ids(comm: &[usize]) -> (Vec<usize>, usize) {
    let mut map: BTreeMap<usize, usize> = BTreeMap::new();
    let mut out = Vec::with_capacity(comm.len());
    let mut next = 0usize;
    for &c in comm {
        let id = *map.entry(c).or_insert_with(|| {
            let cur = next;
            next += 1;
            cur
        });
        out.push(id);
    }
    (out, next)
}
