/**
 * Deterministic topological orbit layering via Tarjan SCC condensation +
 * Kahn's longest-path layering on the condensed DAG.
 *
 * Guarantees:
 * - For every acyclic edge `u -> v`, `rawDepth(u) < rawDepth(v)` (dependencies flow outward).
 * - Nodes in a cycle (SCC of size > 1) share the same topological orbit.
 * - Dynamic orbit count (`1..maxOrbits`, default max 10), monotonically compressed only when
 *   the DAG depth exceeds `maxOrbits`.
 */

export const MAX_DYNAMIC_ORBITS = 10;

export interface TopologicalOrbitResult {
  orbitById: Map<string, number>;
  rawDepthById: Map<string, number>;
  maxOrbit: number;
}

export interface TopologicalOrbitOptions {
  /** Optional minimum starting depth for specific node IDs (e.g., 1 for non-entrypoint services when entrypoints exist). */
  minDepthById?: Map<string, number>;
  /** Optional set of node IDs anchored at Orbit 0 even if isolated (e.g., App / Ingress / CliTool). */
  pinnedRootIds?: Set<string>;
}

export function computeTopologicalOrbitLayers(
  nodeIds: string[],
  edges: Array<{ source: string; target: string }>,
  maxOrbits = MAX_DYNAMIC_ORBITS,
  options?: TopologicalOrbitOptions
): TopologicalOrbitResult {
  const orbitById = new Map<string, number>();
  const rawDepthById = new Map<string, number>();
  if (nodeIds.length === 0) {
    return { orbitById, rawDepthById, maxOrbit: 0 };
  }

  const sortedIds = Array.from(new Set(nodeIds)).sort();
  const adj = new Map<string, Set<string>>();
  for (const id of sortedIds) adj.set(id, new Set());
  for (const e of edges) {
    if (e.source !== e.target && adj.has(e.source) && adj.has(e.target)) {
      adj.get(e.source)!.add(e.target);
    }
  }

  // 1. Full Tarjan SCC condensation (including singleton components)
  let index = 0;
  const indices = new Map<string, number>();
  const lowlink = new Map<string, number>();
  const onStack = new Set<string>();
  const stack: string[] = [];
  const sccs: string[][] = [];

  const strongConnect = (v: string) => {
    indices.set(v, index);
    lowlink.set(v, index);
    index += 1;
    stack.push(v);
    onStack.add(v);

    const neighbors = Array.from(adj.get(v) ?? []).sort();
    for (const w of neighbors) {
      if (!indices.has(w)) {
        strongConnect(w);
        lowlink.set(v, Math.min(lowlink.get(v)!, lowlink.get(w)!));
      } else if (onStack.has(w)) {
        lowlink.set(v, Math.min(lowlink.get(v)!, indices.get(w)!));
      }
    }

    if (lowlink.get(v) === indices.get(v)) {
      const comp: string[] = [];
      while (stack.length > 0) {
        const w = stack.pop()!;
        onStack.delete(w);
        comp.push(w);
        if (w === v) break;
      }
      sccs.push(comp);
    }
  };

  for (const id of sortedIds) {
    if (!indices.has(id)) strongConnect(id);
  }

  const numSccs = sccs.length;
  const nodeToScc = new Map<string, number>();
  sccs.forEach((comp, cid) => {
    for (const nid of comp) nodeToScc.set(nid, cid);
  });

  // 2. Build condensed DAG and run Kahn's longest-path layering
  const dagAdj: Array<Set<number>> = Array.from({ length: numSccs }, () => new Set<number>());
  const inDeg = new Int32Array(numSccs);

  for (const [src, targets] of adj.entries()) {
    const sc = nodeToScc.get(src)!;
    for (const tgt of targets) {
      const tc = nodeToScc.get(tgt)!;
      if (sc !== tc && !dagAdj[sc].has(tc)) {
        dagAdj[sc].add(tc);
        inDeg[tc] += 1;
      }
    }
  }

  const origInDeg = Int32Array.from(inDeg);
  const compDepth = new Int32Array(numSccs);
  const queue: number[] = [];
  for (let c = 0; c < numSccs; c++) {
    if (options?.minDepthById) {
      let minD = 0;
      for (const nid of sccs[c]) {
        const md = options.minDepthById.get(nid);
        if (md !== undefined && md > minD) minD = md;
      }
      compDepth[c] = minD;
    }
    if (inDeg[c] === 0) queue.push(c);
  }

  let head = 0;
  while (head < queue.length) {
    const c = queue[head++];
    const nextD = compDepth[c] + 1;
    for (const nxt of dagAdj[c]) {
      if (nextD > compDepth[nxt]) {
        compDepth[nxt] = nextD;
      }
      inDeg[nxt] -= 1;
      if (inDeg[nxt] === 0) {
        queue.push(nxt);
      }
    }
  }

  // Place completely isolated non-pinned components (inDeg == 0 && outDeg == 0) on the outermost
  // code layer instead of bloating Orbit 0 at the center.
  let maxConnectedDepth = 0;
  for (let c = 0; c < numSccs; c++) {
    const isIsolated = origInDeg[c] === 0 && dagAdj[c].size === 0 && sccs[c].length === 1;
    if (!isIsolated && compDepth[c] > maxConnectedDepth) {
      maxConnectedDepth = compDepth[c];
    }
  }
  if (maxConnectedDepth > 0) {
    for (let c = 0; c < numSccs; c++) {
      const isIsolated = origInDeg[c] === 0 && dagAdj[c].size === 0 && sccs[c].length === 1;
      if (isIsolated) {
        const isPinnedRoot = sccs[c].some((nid) => options?.pinnedRootIds?.has(nid));
        if (!isPinnedRoot) {
          compDepth[c] = maxConnectedDepth;
        }
      }
    }
  }

  // 3. Map raw depths onto dynamic orbits (capped at `maxOrbits`)
  let maxDepth = 0;
  for (let c = 0; c < numSccs; c++) {
    if (compDepth[c] > maxDepth) maxDepth = compDepth[c];
  }
  const cap = Math.max(1, Math.floor(maxOrbits));
  const compress = (d: number): number => {
    if (maxDepth + 1 <= cap) return d;
    if (cap <= 1) return 0;
    if (d <= 0) return 0;
    if (d >= maxDepth) return cap - 1;
    return 1 + Math.floor(((d - 1) * (cap - 2)) / (maxDepth - 1));
  };

  let maxOrbit = 0;
  sccs.forEach((comp, cid) => {
    const rawD = compDepth[cid];
    const orb = compress(rawD);
    if (orb > maxOrbit) maxOrbit = orb;
    for (const nid of comp) {
      orbitById.set(nid, orb);
      rawDepthById.set(nid, rawD);
    }
  });

  return { orbitById, rawDepthById, maxOrbit };
}

/**
 * Helper for concentric layout engines: buckets nodes dynamically by their non-negative
 * `echelonTier` (capped at `MAX_DYNAMIC_ORBITS - 1`, i.e. 0..9) and returns populated tiers
 * sorted in ascending order (center outward).
 */
export function bucketNodesByDynamicOrbit<T extends { id: string; echelonTier: number }>(
  nodes: T[],
  customOrbitOrder?: number[]
): {
  orbitBuckets: Map<number, string[]>;
  effectiveOrder: number[];
} {
  const orbitBuckets = new Map<number, string[]>();
  for (const node of nodes) {
    const ech = Math.max(0, Math.min(MAX_DYNAMIC_ORBITS - 1, Math.floor(node.echelonTier)));
    let list = orbitBuckets.get(ech);
    if (!list) {
      list = [];
      orbitBuckets.set(ech, list);
    }
    list.push(node.id);
  }

  const populatedTiers = Array.from(orbitBuckets.keys()).sort((a, b) => a - b);
  let effectiveOrder = populatedTiers;
  if (customOrbitOrder && customOrbitOrder.length > 0) {
    const populatedSet = new Set(populatedTiers);
    const seen = new Set<number>();
    const validCustom: number[] = [];
    for (const t of customOrbitOrder) {
      if (populatedSet.has(t) && !seen.has(t)) {
        seen.add(t);
        validCustom.push(t);
      }
    }
    const missing = populatedTiers.filter((t) => !seen.has(t));
    effectiveOrder = [...validCustom, ...missing];
  }

  return { orbitBuckets, effectiveOrder };
}
