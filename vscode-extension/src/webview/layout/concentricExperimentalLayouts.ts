/**
 * Experimental Concentric Orbital Layout Algorithms:
 *
 * 1. Gravity Core (`concentric-gravity`):
 *    Weighted directed PageRank selects the dominant gravitational core at r = 0
 *    (e.g. Shared Databases in DB-centric systems, Event Bus in event-driven systems,
 *    or Core Service in hub-and-spoke systems). Direct neighbors + directed bridges
 *    form Ring 1 ordered for minimum edge crossings; peripheral satellites sit on
 *    outer rings directly adjacent to their Ring-1 neighbors; isolated nodes sit in
 *    the largest open outer gap.
 *
 * 2. Onion (`concentric-onion`):
 *    Inverted topological layering (Clean / Onion Architecture): pure sinks sit at
 *    the center (Orbit 0), layers expand outward toward entrypoints (Apps / CLI),
 *    and isolated nodes occupy the outermost ring.
 *
 * 3. Centrality Rings (`concentric-centrality`):
 *    Undirected composite centrality (PageRank + weighted degree + k-core shell)
 *    partitions connected nodes from heaviest hub(s) in the center to peripheral
 *    nodes outward, independent of edge direction.
 *
 * 4. Radial Backbone (`concentric-backbone`):
 *    Maximum-weight spanning tree rooted at the highest-gravity hub, allocating
 *    proportional angular wedges to subtrees at BFS tree-depth rings so branches
 *    stay localized in sectors with minimal cross-chords.
 */

import {
  ConcentricNodeInput,
  ConcentricEdgeInput,
  ConcentricLayoutResult,
  ConcentricOrbitGuide,
  circularMean,
  normalizeAngle,
  normRad,
  optimizeSlotAssignment,
} from './concentricLayout';
import { computeTopologicalOrbitLayers } from './topologicalOrbits';

interface RingBucket {
  levelIndex: number;
  shortLabel: string;
  title: string;
  nodeIds: string[];
  freeSatellitePlacement?: boolean;
}

interface GraphMetrics {
  nodeIds: string[];
  nodeSet: Set<string>;
  outAdj: Map<string, Map<string, number>>;
  inAdj: Map<string, Map<string, number>>;
  undirAdj: Map<string, Map<string, number>>;
  graphAdjList: Map<string, Array<{ neighborId: string; weight: number }>>;
  inDeg: Map<string, number>;
  outDeg: Map<string, number>;
  weightedIn: Map<string, number>;
  weightedOut: Map<string, number>;
  weightedDeg: Map<string, number>;
  connectedIds: string[];
  isolatedIds: string[];
}

function edgeWeight(e: ConcentricEdgeInput): number {
  const c = Math.max(1, e.count || 1);
  return 1 + Math.log1p(c);
}

function buildGraphMetrics(
  visibleNodes: ConcentricNodeInput[],
  visibleEdges: ConcentricEdgeInput[]
): GraphMetrics {
  const nodeIds = Array.from(new Set(visibleNodes.map((n) => n.id))).sort();
  const nodeSet = new Set(nodeIds);
  const outAdj = new Map<string, Map<string, number>>();
  const inAdj = new Map<string, Map<string, number>>();
  const undirAdj = new Map<string, Map<string, number>>();

  for (const id of nodeIds) {
    outAdj.set(id, new Map());
    inAdj.set(id, new Map());
    undirAdj.set(id, new Map());
  }

  for (const e of visibleEdges) {
    const s = e.source;
    const t = e.target;
    if (!s || !t || s === t || !nodeSet.has(s) || !nodeSet.has(t)) continue;
    const w = edgeWeight(e);
    outAdj.get(s)!.set(t, (outAdj.get(s)!.get(t) ?? 0) + w);
    inAdj.get(t)!.set(s, (inAdj.get(t)!.get(s) ?? 0) + w);
    undirAdj.get(s)!.set(t, (undirAdj.get(s)!.get(t) ?? 0) + w);
    undirAdj.get(t)!.set(s, (undirAdj.get(t)!.get(s) ?? 0) + w);
  }

  const inDeg = new Map<string, number>();
  const outDeg = new Map<string, number>();
  const weightedIn = new Map<string, number>();
  const weightedOut = new Map<string, number>();
  const weightedDeg = new Map<string, number>();
  const graphAdjList = new Map<string, Array<{ neighborId: string; weight: number }>>();
  const connectedIds: string[] = [];
  const isolatedIds: string[] = [];

  for (const id of nodeIds) {
    const ins = inAdj.get(id)!;
    const outs = outAdj.get(id)!;
    const undir = undirAdj.get(id)!;
    inDeg.set(id, ins.size);
    outDeg.set(id, outs.size);

    let wIn = 0;
    for (const w of ins.values()) wIn += w;
    let wOut = 0;
    for (const w of outs.values()) wOut += w;
    weightedIn.set(id, wIn);
    weightedOut.set(id, wOut);

    let wTot = 0;
    const list: Array<{ neighborId: string; weight: number }> = [];
    for (const [nbr, w] of undir.entries()) {
      wTot += w;
      list.push({ neighborId: nbr, weight: w });
    }
    weightedDeg.set(id, wTot);
    graphAdjList.set(id, list);

    if (undir.size > 0) {
      connectedIds.push(id);
    } else {
      isolatedIds.push(id);
    }
  }

  return {
    nodeIds,
    nodeSet,
    outAdj,
    inAdj,
    undirAdj,
    graphAdjList,
    inDeg,
    outDeg,
    weightedIn,
    weightedOut,
    weightedDeg,
    connectedIds,
    isolatedIds,
  };
}

/**
 * Weighted directed PageRank on connected nodes.
 * Pure sinks naturally accumulate the highest score when multiple upstream roles/services
 * flow into them, while hubs with strong incoming chains win in hub-and-spoke systems.
 */
function computeWeightedPageRank(metrics: GraphMetrics, damping = 0.85, iterations = 40): Map<string, number> {
  const ids = metrics.connectedIds;
  const n = ids.length;
  const rank = new Map<string, number>();
  if (n === 0) return rank;

  const init = 1 / n;
  for (const id of ids) rank.set(id, init);

  for (let iter = 0; iter < iterations; iter++) {
    let danglingMass = 0;
    for (const id of ids) {
      if ((metrics.outAdj.get(id)?.size ?? 0) === 0) {
        danglingMass += rank.get(id) ?? 0;
      }
    }

    const next = new Map<string, number>();
    const base = (1 - damping) / n + (damping * danglingMass) / n;
    for (const id of ids) {
      next.set(id, base);
    }

    for (const src of ids) {
      const outs = metrics.outAdj.get(src)!;
      if (outs.size === 0) continue;
      const totalOutW = metrics.weightedOut.get(src) || 1;
      const srcRank = rank.get(src) ?? 0;
      for (const [tgt, w] of outs.entries()) {
        next.set(tgt, (next.get(tgt) ?? base) + damping * srcRank * (w / totalOutW));
      }
    }

    for (const id of ids) {
      rank.set(id, next.get(id) ?? base);
    }
  }

  return rank;
}

/**
 * Exact k-core shell number on the undirected graph.
 */
function computeKCoreShells(metrics: GraphMetrics): Map<string, number> {
  const deg = new Map<string, number>();
  const remaining = new Set<string>(metrics.connectedIds);
  for (const id of remaining) {
    deg.set(id, metrics.undirAdj.get(id)?.size ?? 0);
  }
  const core = new Map<string, number>();
  let currentK = 0;
  while (remaining.size > 0) {
    let minId = '';
    let minDeg = Infinity;
    for (const id of remaining) {
      const d = deg.get(id) ?? 0;
      if (d < minDeg || (d === minDeg && id < minId)) {
        minDeg = d;
        minId = id;
      }
    }
    currentK = Math.max(currentK, minDeg);
    core.set(minId, currentK);
    remaining.delete(minId);
    for (const nbr of metrics.undirAdj.get(minId)?.keys() ?? []) {
      if (remaining.has(nbr)) {
        deg.set(nbr, Math.max(0, (deg.get(nbr) ?? 1) - 1));
      }
    }
  }
  return core;
}

/** Equispaced slot angles avoiding the 12 o'clock (-PI/2) orbit badge zone. */
function getEquispacedSlots(count: number, radius: number): number[] {
  if (count === 0) return [];
  if (count === 1) return [Math.PI / 2];
  const badgeHalf = Math.max(Math.PI / 15, 70 / Math.max(1, radius));
  const available = 2 * Math.PI - 2 * badgeHalf;
  const step = available / count;
  const startAngle = -Math.PI / 2 + badgeHalf + step / 2;
  return Array.from({ length: count }, (_, i) => normalizeAngle(startAngle + i * step));
}

/** Counts circular chord crossings among edges internal to a ring given slot index per node. */
function countCircularCrossings(
  order: string[],
  internalEdges: Array<[number, number]>
): number {
  const n = order.length;
  if (n < 4 || internalEdges.length < 2) return 0;
  const pos = new Int32Array(n);
  for (let i = 0; i < n; i++) pos[i] = i;

  let crossings = 0;
  for (let i = 0; i < internalEdges.length; i++) {
    let [a, b] = internalEdges[i];
    if (a > b) [a, b] = [b, a];
    for (let j = i + 1; j < internalEdges.length; j++) {
      let [c, d] = internalEdges[j];
      if (c > d) [c, d] = [d, c];
      if (a === c || a === d || b === c || b === d) continue;
      const cInside = c > a && c < b;
      const dInside = d > a && d < b;
      if (cInside !== dInside) crossings++;
    }
  }
  return crossings;
}

/**
 * Finds a circular ordering of `ringNodes` minimizing:
 * 1. Intra-ring chord crossings (highest weight)
 * 2. Circular spread of nodes sharing an outer satellite neighbor (keeps satellite anchors adjacent!)
 * 3. Total weighted intra-ring chord distance
 */
function orderPrimaryRing(
  ringNodes: string[],
  metrics: GraphMetrics,
  outerNeighborGroups: string[][]
): string[] {
  const n = ringNodes.length;
  if (n <= 2) return [...ringNodes];

  const idxOf = new Map<string, number>();
  ringNodes.forEach((id, i) => idxOf.set(id, i));

  // Build unique undirected edges inside this ring
  const ringEdges: Array<{ u: number; v: number; w: number }> = [];
  for (let i = 0; i < n; i++) {
    const id = ringNodes[i];
    for (const [nbr, w] of metrics.undirAdj.get(id)?.entries() ?? []) {
      const j = idxOf.get(nbr);
      if (j !== undefined && j > i) {
        ringEdges.push({ u: i, v: j, w });
      }
    }
  }

  // Convert outer satellite groups (sets of ring node indices sharing an outer neighbor)
  const satGroups: number[][] = [];
  for (const grp of outerNeighborGroups) {
    const mapped = grp.map((id) => idxOf.get(id)).filter((v): v is number => v !== undefined);
    if (mapped.length >= 2 && mapped.length < n) {
      satGroups.push(mapped);
    }
  }

  const circDist = (p1: number, p2: number): number => {
    const d = Math.abs(p1 - p2);
    return Math.min(d, n - d);
  };

  const evaluatePerm = (perm: number[]): number => {
    const posOf = new Int32Array(n);
    for (let slot = 0; slot < n; slot++) posOf[perm[slot]] = slot;

    const mappedEdges: Array<[number, number]> = ringEdges.map((e) => [posOf[e.u], posOf[e.v]]);
    const crossings = countCircularCrossings(ringNodes, mappedEdges);

    let chordCost = 0;
    for (const e of ringEdges) {
      const d = circDist(posOf[e.u], posOf[e.v]);
      chordCost += e.w * (d * d);
    }

    let satPenalty = 0;
    for (const grp of satGroups) {
      // Penalize non-adjacent anchors of an outer satellite so satellites stay clean & crossing-free
      for (let i = 0; i < grp.length; i++) {
        for (let j = i + 1; j < grp.length; j++) {
          const d = circDist(posOf[grp[i]], posOf[grp[j]]);
          if (d > 1) satPenalty += (d - 1) * 18;
        }
      }
    }

    return crossings * 1000 + satPenalty + chordCost;
  };

  // For n <= 8, fix node 0 at slot 0 and exhaustively test all (n - 1)! permutations (max 5040, < 2ms)
  if (n <= 8) {
    const bestPerm = Array.from({ length: n }, (_, i) => i);
    let bestCost = evaluatePerm(bestPerm);
    const rest = Array.from({ length: n - 1 }, (_, i) => i + 1);
    const cur = new Array<number>(n);
    cur[0] = 0;

    // Heap's algorithm over `rest`
    const c = new Int32Array(rest.length);
    const check = () => {
      for (let i = 0; i < rest.length; i++) cur[i + 1] = rest[i];
      const cost = evaluatePerm(cur);
      if (cost < bestCost) {
        bestCost = cost;
        for (let i = 0; i < n; i++) bestPerm[i] = cur[i];
      }
    };
    check();
    let i = 0;
    while (i < rest.length) {
      if (c[i] < i) {
        const swapIdx = i % 2 === 0 ? 0 : c[i];
        const tmp = rest[swapIdx];
        rest[swapIdx] = rest[i];
        rest[i] = tmp;
        check();
        c[i] += 1;
        i = 0;
      } else {
        c[i] = 0;
        i += 1;
      }
    }
    return bestPerm.map((idx) => ringNodes[idx]);
  }

  // For n > 8: greedy high-affinity chain + 2-opt circular swap refinement
  const unvisited = new Set<number>(Array.from({ length: n }, (_, i) => i));
  let start = 0;
  let maxW = -1;
  for (let i = 0; i < n; i++) {
    const w = metrics.weightedDeg.get(ringNodes[i]) ?? 0;
    if (w > maxW) {
      maxW = w;
      start = i;
    }
  }
  const perm: number[] = [start];
  unvisited.delete(start);
  while (unvisited.size > 0) {
    const lastId = ringNodes[perm[perm.length - 1]];
    let bestCand = -1;
    let bestW = -1;
    for (const cand of unvisited) {
      const w = metrics.undirAdj.get(lastId)?.get(ringNodes[cand]) ?? 0;
      if (w > bestW) {
        bestW = w;
        bestCand = cand;
      }
    }
    const next = bestCand >= 0 ? bestCand : unvisited.values().next().value!;
    perm.push(next);
    unvisited.delete(next);
  }

  let bestCost = evaluatePerm(perm);
  let improved = true;
  let passes = 0;
  while (improved && passes < 12) {
    improved = false;
    passes++;
    for (let i = 0; i < n; i++) {
      for (let j = i + 1; j < n; j++) {
        const tmp = perm[i];
        perm[i] = perm[j];
        perm[j] = tmp;
        const cost = evaluatePerm(perm);
        if (cost < bestCost - 1e-6) {
          bestCost = cost;
          improved = true;
        } else {
          perm[j] = perm[i];
          perm[i] = tmp;
        }
      }
    }
  }
  return perm.map((idx) => ringNodes[idx]);
}

/**
 * Places sparse outer satellites directly adjacent to their inner-ring neighbors,
 * and drops isolated nodes cleanly into the widest open angular gap (avoiding 12 o'clock).
 */
function placeSparseOuterRing(
  ringNodeIds: string[],
  orbitRadius: number,
  minArcSpacing: number,
  nodeAngles: Map<string, number>,
  nodeRadii: Map<string, number>,
  metrics: GraphMetrics
): void {
  const minSep = Math.min(Math.PI / 2, Math.max(0.42, minArcSpacing / Math.max(1, orbitRadius)));
  const badgeHalf = Math.max(Math.PI / 14, 72 / Math.max(1, orbitRadius));

  const isInBadgeZone = (ang: number): boolean => {
    const diff = Math.abs(normalizeAngle(ang - -Math.PI / 2));
    return diff < badgeHalf;
  };
  const clampOutOfBadge = (ang: number): number => {
    if (!isInBadgeZone(ang)) return normalizeAngle(ang);
    const diff = normalizeAngle(ang - -Math.PI / 2);
    return normalizeAngle(diff >= 0 ? -Math.PI / 2 + badgeHalf : -Math.PI / 2 - badgeHalf);
  };

  const connectedSatellites: Array<{ id: string; targetAngle: number }> = [];
  const isolatedSatellites: string[] = [];

  for (const id of ringNodeIds) {
    const nbrAngles: Array<{ angle: number; weight: number }> = [];
    for (const [nbr, w] of metrics.undirAdj.get(id)?.entries() ?? []) {
      const ang = nodeAngles.get(nbr);
      const r = nodeRadii.get(nbr) ?? 0;
      if (ang !== undefined && r > 0) {
        nbrAngles.push({ angle: ang, weight: w });
      }
    }
    if (nbrAngles.length > 0) {
      connectedSatellites.push({ id, targetAngle: clampOutOfBadge(circularMean(nbrAngles)) });
    } else {
      isolatedSatellites.push(id);
    }
  }

  connectedSatellites.sort((a, b) => normRad(a.targetAngle) - normRad(b.targetAngle));
  const placed: Array<{ id: string; angle: number }> = [];

  for (const sat of connectedSatellites) {
    let ang = sat.targetAngle;
    for (let attempt = 0; attempt < 16; attempt++) {
      const tooClose = placed.some((p) => Math.abs(normalizeAngle(ang - p.angle)) < minSep);
      if (!tooClose && !isInBadgeZone(ang)) break;
      const step = (Math.floor(attempt / 2) + 1) * (minSep * 0.55);
      ang = clampOutOfBadge(sat.targetAngle + (attempt % 2 === 0 ? step : -step));
    }
    placed.push({ id: sat.id, angle: ang });
  }

  // Place isolated nodes into the largest empty angular gap on this ring (typically opposite satellites)
  if (isolatedSatellites.length > 0) {
    // Include 12 o'clock badge as a virtual obstacle so isolated nodes never collide with it
    const obstacles = [normRad(-Math.PI / 2), ...placed.map((p) => normRad(p.angle))].sort((a, b) => a - b);
    let bestGapStart = 0;
    let bestGapSpan = -1;
    for (let i = 0; i < obstacles.length; i++) {
      const a = obstacles[i];
      const b = i + 1 < obstacles.length ? obstacles[i + 1] : obstacles[0] + 2 * Math.PI;
      const span = b - a;
      if (span > bestGapSpan) {
        bestGapSpan = span;
        bestGapStart = a;
      }
    }
    const step = bestGapSpan / (isolatedSatellites.length + 1);
    isolatedSatellites.forEach((id, idx) => {
      const ang = clampOutOfBadge(normalizeAngle(bestGapStart + step * (idx + 1)));
      placed.push({ id, angle: ang });
    });
  }

  for (const p of placed) {
    nodeAngles.set(p.id, p.angle);
    nodeRadii.set(p.id, orbitRadius);
  }
}

/**
 * Shared concentric ring builder: computes radii, places center/primary/outer rings,
 * minimizes crossings and edge lengths, and emits a standard `ConcentricLayoutResult`.
 */
function buildConcentricResultFromRings(
  rings: RingBucket[],
  metrics: GraphMetrics,
  spacing = 1.0,
  orbitDistance?: number,
  minNodeDistance?: number
): ConcentricLayoutResult {
  const nonEmptyRings = rings.filter((r) => r.nodeIds.length > 0);
  const minArcSpacing = Math.round((minNodeDistance ?? 125) * spacing);
  const radialStep = Math.round((orbitDistance ?? 320) * spacing);

  const populatedOrbits: ConcentricLayoutResult['populatedOrbits'] = [];
  let prevRadius = 0;
  nonEmptyRings.forEach((ring, idx) => {
    const count = ring.nodeIds.length;
    let r: number;
    if (idx === 0) {
      r = count <= 1 ? 0 : Math.max(Math.round(105 * spacing), (count * minArcSpacing) / (2 * Math.PI));
    } else {
      const minCircumRadius = (count * minArcSpacing) / (2 * Math.PI);
      r = Math.max(prevRadius + radialStep, minCircumRadius);
    }
    populatedOrbits.push({
      levelIndex: ring.levelIndex,
      label: `${ring.shortLabel}: ${ring.title}`,
      shortLabel: ring.shortLabel,
      title: ring.title,
      nodeIds: [...ring.nodeIds],
      radius: r,
    });
    prevRadius = r;
  });

  const nodeAngles = new Map<string, number>();
  const nodeRadii = new Map<string, number>();
  for (const orb of populatedOrbits) {
    for (const id of orb.nodeIds) nodeRadii.set(id, orb.radius);
  }

  // Center node at r = 0
  let firstNonZeroIdx = 0;
  if (populatedOrbits.length > 0 && populatedOrbits[0].radius === 0) {
    for (const id of populatedOrbits[0].nodeIds) {
      nodeAngles.set(id, 0);
    }
    firstNonZeroIdx = 1;
  }

  // Primary non-zero ring: exact/2-opt crossing minimization + outer satellite anchor grouping
  if (firstNonZeroIdx < populatedOrbits.length) {
    const primaryOrbit = populatedOrbits[firstNonZeroIdx];
    const primarySet = new Set(primaryOrbit.nodeIds);
    const outerGroups: string[][] = [];
    for (let rIdx = firstNonZeroIdx + 1; rIdx < populatedOrbits.length; rIdx++) {
      for (const outId of populatedOrbits[rIdx].nodeIds) {
        const anchors: string[] = [];
        for (const nbr of metrics.undirAdj.get(outId)?.keys() ?? []) {
          if (primarySet.has(nbr)) anchors.push(nbr);
        }
        if (anchors.length >= 2) outerGroups.push(anchors);
      }
    }

    const ordered = orderPrimaryRing(primaryOrbit.nodeIds, metrics, outerGroups);
    const slots = getEquispacedSlots(ordered.length, primaryOrbit.radius);
    ordered.forEach((id, i) => {
      nodeAngles.set(id, slots[i]);
      nodeRadii.set(id, primaryOrbit.radius);
    });
  }

  // Subsequent outer rings
  for (let idx = firstNonZeroIdx + 1; idx < populatedOrbits.length; idx++) {
    const orb = populatedOrbits[idx];
    const cfg = nonEmptyRings[idx];
    if (cfg.freeSatellitePlacement && orb.nodeIds.length <= 4) {
      placeSparseOuterRing(orb.nodeIds, orb.radius, minArcSpacing, nodeAngles, nodeRadii, metrics);
    } else {
      const slots = getEquispacedSlots(orb.nodeIds.length, orb.radius);
      optimizeSlotAssignment(orb.nodeIds, slots, orb.radius, nodeAngles, nodeRadii, metrics.graphAdjList, false);
    }
  }

  // Assemble final coordinates & orbit guides
  const positions = new Map<string, { x: number; y: number }>();
  for (const id of metrics.nodeIds) {
    const r = nodeRadii.get(id) ?? 0;
    const ang = nodeAngles.get(id) ?? 0;
    positions.set(id, {
      x: Math.round(r * Math.cos(ang)),
      y: Math.round(r * Math.sin(ang)),
    });
  }

  const guides: ConcentricOrbitGuide[] = populatedOrbits
    .filter((o) => o.radius > 0)
    .map((o) => ({
      radius: o.radius,
      label: o.label,
      shortLabel: o.shortLabel,
      title: o.title,
      levelIndex: o.levelIndex,
      count: o.nodeIds.length,
    }));

  return { positions, nodeAngles, nodeRadii, guides, populatedOrbits };
}

/**
 * 1. GRAVITY CORE (`concentric-gravity`)
 *
 * Places the single dominant gravitational hub (highest weighted PageRank) dead-center at r = 0,
 * direct neighbors + directed bridges on Ring 1 (crossing-minimized), peripheral satellites on
 * Ring 2 directly next to their Ring-1 neighbors, and isolated nodes in the largest open outer gap.
 */
export function computeConcentricGravityLayout(
  visibleNodes: ConcentricNodeInput[],
  visibleEdges: ConcentricEdgeInput[],
  spacing = 1.0,
  orbitDistance?: number,
  minNodeDistance?: number
): ConcentricLayoutResult {
  const metrics = buildGraphMetrics(visibleNodes, visibleEdges);
  if (metrics.nodeIds.length === 0) {
    return { positions: new Map(), nodeAngles: new Map(), nodeRadii: new Map(), guides: [], populatedOrbits: [] };
  }

  if (metrics.connectedIds.length === 0) {
    return buildConcentricResultFromRings(
      [{ levelIndex: 0, shortLabel: 'Orbit 0', title: 'Isolated Nodes', nodeIds: metrics.isolatedIds }],
      metrics,
      spacing,
      orbitDistance,
      minNodeDistance
    );
  }

  const pr = computeWeightedPageRank(metrics);
  const ranked = [...metrics.connectedIds].sort((a, b) => {
    const diff = (pr.get(b) ?? 0) - (pr.get(a) ?? 0);
    if (Math.abs(diff) > 1e-6) return diff;
    const inDiff = (metrics.weightedIn.get(b) ?? 0) - (metrics.weightedIn.get(a) ?? 0);
    if (Math.abs(inDiff) > 1e-6) return inDiff;
    return a.localeCompare(b);
  });

  const coreId = ranked[0];
  const coreNeighbors = new Set<string>(metrics.undirAdj.get(coreId)?.keys() ?? []);

  // BFS distance from core across connected component(s)
  const distFromCore = new Map<string, number>([[coreId, 0]]);
  const queue: string[] = [coreId];
  let qHead = 0;
  while (qHead < queue.length) {
    const cur = queue[qHead++];
    const d = distFromCore.get(cur)!;
    for (const nbr of metrics.undirAdj.get(cur)?.keys() ?? []) {
      if (!distFromCore.has(nbr)) {
        distFromCore.set(nbr, d + 1);
        queue.push(nbr);
      }
    }
  }

  const ring1 = new Set<string>(coreNeighbors);

  // Promote distance-2 directed bridges (inDeg > 0 && outDeg > 0 with both an incoming and outgoing
  // neighbor in Ring 1, e.g. `CLI Tools -> Apps -> Services`) into Ring 1 so the active ring is cohesive,
  // while keeping pure peripheral leaves (like `Shared Topics` or external sinks) on the outer ring!
  for (const id of metrics.connectedIds) {
    if (id === coreId || ring1.has(id)) continue;
    if (distFromCore.get(id) !== 2) continue;
    const hasInFromRing1 = Array.from(metrics.inAdj.get(id)?.keys() ?? []).some((n) => ring1.has(n));
    const hasOutToRing1 = Array.from(metrics.outAdj.get(id)?.keys() ?? []).some((n) => ring1.has(n));
    if (hasInFromRing1 && hasOutToRing1) {
      ring1.add(id);
    }
  }

  // Group remaining connected nodes by hop distance (capped cleanly into 1-2 outer rings)
  const outerByHop = new Map<number, string[]>();
  for (const id of metrics.connectedIds) {
    if (id === coreId || ring1.has(id)) continue;
    const d = distFromCore.get(id);
    const hopBucket = d === undefined ? 3 : Math.min(3, Math.max(2, d));
    const list = outerByHop.get(hopBucket) ?? [];
    list.push(id);
    outerByHop.set(hopBucket, list);
  }

  const rings: RingBucket[] = [
    { levelIndex: 0, shortLabel: 'Core', title: 'Architectural Gravity Core', nodeIds: [coreId] },
    { levelIndex: 1, shortLabel: 'Orbit 1', title: 'Core Orbit', nodeIds: Array.from(ring1).sort() },
  ];

  const hopKeys = Array.from(outerByHop.keys()).sort((a, b) => a - b);
  hopKeys.forEach((hk, i) => {
    const ids = outerByHop.get(hk) ?? [];
    if (ids.length > 0) {
      rings.push({
        levelIndex: 2 + i,
        shortLabel: `Orbit ${2 + i}`,
        title: i === 0 ? 'Satellites & Periphery' : 'Outer Periphery',
        nodeIds: ids.sort(),
        freeSatellitePlacement: true,
      });
    }
  });

  // Append isolated nodes to the outermost ring if it is sparse (like IaC opposite Shared Topics),
  // or create a dedicated outermost ring when outer rings are dense.
  if (metrics.isolatedIds.length > 0) {
    const lastRing = rings[rings.length - 1];
    if (rings.length >= 3 && lastRing.nodeIds.length + metrics.isolatedIds.length <= 4) {
      lastRing.nodeIds.push(...metrics.isolatedIds);
      lastRing.freeSatellitePlacement = true;
    } else {
      rings.push({
        levelIndex: rings.length,
        shortLabel: `Orbit ${rings.length}`,
        title: 'Standalone & Infrastructure',
        nodeIds: [...metrics.isolatedIds],
        freeSatellitePlacement: true,
      });
    }
  }

  return buildConcentricResultFromRings(rings, metrics, spacing, orbitDistance, minNodeDistance);
}

/**
 * 2. ONION — SINKS IN CENTER (`concentric-onion`)
 *
 * Inverted topological layering (Clean / Onion Architecture):
 * Dependencies point inward — pure sinks (databases, core libraries, shared topics) sit in
 * the innermost orbit, upstream services wrap around them, entrypoints (Apps/CLI) occupy
 * the outer active ring, and isolated nodes sit on the outermost ring.
 */
export function computeConcentricOnionLayout(
  visibleNodes: ConcentricNodeInput[],
  visibleEdges: ConcentricEdgeInput[],
  spacing = 1.0,
  orbitDistance?: number,
  minNodeDistance?: number
): ConcentricLayoutResult {
  const metrics = buildGraphMetrics(visibleNodes, visibleEdges);
  if (metrics.nodeIds.length === 0) {
    return { positions: new Map(), nodeAngles: new Map(), nodeRadii: new Map(), guides: [], populatedOrbits: [] };
  }

  if (metrics.connectedIds.length === 0) {
    return buildConcentricResultFromRings(
      [{ levelIndex: 0, shortLabel: 'Orbit 0', title: 'Isolated Nodes', nodeIds: metrics.isolatedIds }],
      metrics,
      spacing,
      orbitDistance,
      minNodeDistance
    );
  }

  // Reverse edge direction so sinks become depth 0 and entrypoints move outward
  const reversedEdges = visibleEdges
    .filter((e) => e.source !== e.target && metrics.nodeSet.has(e.source) && metrics.nodeSet.has(e.target))
    .map((e) => ({ source: e.target, target: e.source }));

  const topo = computeTopologicalOrbitLayers(metrics.connectedIds, reversedEdges, 6);
  const byLayer = new Map<number, string[]>();
  for (const id of metrics.connectedIds) {
    const layer = topo.orbitById.get(id) ?? 0;
    const list = byLayer.get(layer) ?? [];
    list.push(id);
    byLayer.set(layer, list);
  }

  const layerKeys = Array.from(byLayer.keys()).sort((a, b) => a - b);
  const rings: RingBucket[] = layerKeys.map((lk, idx) => ({
    levelIndex: idx,
    shortLabel: idx === 0 ? 'Core' : `Ring ${idx}`,
    title:
      idx === 0
        ? 'Foundation & Sinks'
        : idx === layerKeys.length - 1
          ? 'Outer Entrypoints & Clients'
          : `Onion Layer ${idx}`,
    nodeIds: (byLayer.get(lk) ?? []).sort(),
  }));

  if (metrics.isolatedIds.length > 0) {
    rings.push({
      levelIndex: rings.length,
      shortLabel: `Ring ${rings.length}`,
      title: 'Standalone & Infrastructure',
      nodeIds: [...metrics.isolatedIds],
      freeSatellitePlacement: true,
    });
  }

  return buildConcentricResultFromRings(rings, metrics, spacing, orbitDistance, minNodeDistance);
}

/**
 * 3. CENTRALITY RINGS (`concentric-centrality`)
 *
 * Undirected composite centrality (PageRank + weighted degree + k-core shell) places
 * the most structurally central nodes in the middle and progressively less central nodes
 * on outer rings — useful for dense meshes and peer microservices regardless of arrow direction.
 */
export function computeConcentricCentralityLayout(
  visibleNodes: ConcentricNodeInput[],
  visibleEdges: ConcentricEdgeInput[],
  spacing = 1.0,
  orbitDistance?: number,
  minNodeDistance?: number
): ConcentricLayoutResult {
  const metrics = buildGraphMetrics(visibleNodes, visibleEdges);
  if (metrics.nodeIds.length === 0) {
    return { positions: new Map(), nodeAngles: new Map(), nodeRadii: new Map(), guides: [], populatedOrbits: [] };
  }

  if (metrics.connectedIds.length === 0) {
    return buildConcentricResultFromRings(
      [{ levelIndex: 0, shortLabel: 'Orbit 0', title: 'Isolated Nodes', nodeIds: metrics.isolatedIds }],
      metrics,
      spacing,
      orbitDistance,
      minNodeDistance
    );
  }

  const pr = computeWeightedPageRank(metrics);
  const kcore = computeKCoreShells(metrics);

  let maxPr = 1e-9;
  let maxDeg = 1e-9;
  let maxCore = 1;
  for (const id of metrics.connectedIds) {
    maxPr = Math.max(maxPr, pr.get(id) ?? 0);
    maxDeg = Math.max(maxDeg, metrics.weightedDeg.get(id) ?? 0);
    maxCore = Math.max(maxCore, kcore.get(id) ?? 1);
  }

  const scoreById = new Map<string, number>();
  for (const id of metrics.connectedIds) {
    const s =
      0.45 * ((pr.get(id) ?? 0) / maxPr) +
      0.4 * ((metrics.weightedDeg.get(id) ?? 0) / maxDeg) +
      0.15 * ((kcore.get(id) ?? 0) / maxCore);
    scoreById.set(id, s);
  }

  const sorted = [...metrics.connectedIds].sort((a, b) => {
    const diff = (scoreById.get(b) ?? 0) - (scoreById.get(a) ?? 0);
    return Math.abs(diff) > 1e-6 ? diff : a.localeCompare(b);
  });

  const rings: RingBucket[] = [];
  const n = sorted.length;

  if (n <= 3) {
    rings.push({ levelIndex: 0, shortLabel: 'Core', title: 'Central Core', nodeIds: sorted });
  } else {
    // Decide whether Ring 0 is a single clear dominant hub or a small core shell
    const topScore = scoreById.get(sorted[0]) ?? 1;
    const secondScore = scoreById.get(sorted[1]) ?? 0;
    const coreCount = topScore > secondScore * 1.12 || n <= 8 ? 1 : Math.min(3, Math.max(1, Math.round(n * 0.12)));

    const coreNodes = sorted.slice(0, coreCount);
    const rest = sorted.slice(coreCount);
    rings.push({ levelIndex: 0, shortLabel: 'Core', title: 'Highest Centrality Hub', nodeIds: coreNodes });

    if (rest.length <= 5) {
      rings.push({ levelIndex: 1, shortLabel: 'Orbit 1', title: 'Inner Ring', nodeIds: rest });
    } else if (rest.length <= 18) {
      const split = Math.max(3, Math.round(rest.length * 0.45));
      rings.push({ levelIndex: 1, shortLabel: 'Orbit 1', title: 'High Centrality Ring', nodeIds: rest.slice(0, split) });
      rings.push({ levelIndex: 2, shortLabel: 'Orbit 2', title: 'Peripheral Ring', nodeIds: rest.slice(split) });
    } else {
      const s1 = Math.max(4, Math.round(rest.length * 0.25));
      const s2 = Math.max(s1 + 4, Math.round(rest.length * 0.6));
      rings.push({ levelIndex: 1, shortLabel: 'Orbit 1', title: 'Inner Centrality Ring', nodeIds: rest.slice(0, s1) });
      rings.push({ levelIndex: 2, shortLabel: 'Orbit 2', title: 'Mid Centrality Ring', nodeIds: rest.slice(s1, s2) });
      rings.push({ levelIndex: 3, shortLabel: 'Orbit 3', title: 'Outer Periphery', nodeIds: rest.slice(s2) });
    }
  }

  if (metrics.isolatedIds.length > 0) {
    rings.push({
      levelIndex: rings.length,
      shortLabel: `Orbit ${rings.length}`,
      title: 'Standalone & Infrastructure',
      nodeIds: [...metrics.isolatedIds],
      freeSatellitePlacement: true,
    });
  }

  return buildConcentricResultFromRings(rings, metrics, spacing, orbitDistance, minNodeDistance);
}

/**
 * 4. RADIAL BACKBONE (`concentric-backbone`)
 *
 * Extracts a Maximum-Weight Spanning Tree rooted at the highest-gravity hub and lays out
 * each subtree inside its own proportional angular wedge at its tree-depth ring.
 * Ideal for seeing clean hierarchical branches around a hub with minimal long cross-chords.
 */
export function computeConcentricBackboneLayout(
  visibleNodes: ConcentricNodeInput[],
  visibleEdges: ConcentricEdgeInput[],
  spacing = 1.0,
  orbitDistance?: number,
  minNodeDistance?: number
): ConcentricLayoutResult {
  const metrics = buildGraphMetrics(visibleNodes, visibleEdges);
  if (metrics.nodeIds.length === 0) {
    return { positions: new Map(), nodeAngles: new Map(), nodeRadii: new Map(), guides: [], populatedOrbits: [] };
  }

  if (metrics.connectedIds.length === 0) {
    return buildConcentricResultFromRings(
      [{ levelIndex: 0, shortLabel: 'Orbit 0', title: 'Isolated Nodes', nodeIds: metrics.isolatedIds }],
      metrics,
      spacing,
      orbitDistance,
      minNodeDistance
    );
  }

  const pr = computeWeightedPageRank(metrics);
  const rootId = [...metrics.connectedIds].sort((a, b) => {
    const diff = (pr.get(b) ?? 0) - (pr.get(a) ?? 0);
    return Math.abs(diff) > 1e-6 ? diff : a.localeCompare(b);
  })[0];

  // Prim's Maximum-Weight Spanning Tree from rootId
  const inTree = new Set<string>([rootId]);
  const children = new Map<string, string[]>();
  const depthOf = new Map<string, number>([[rootId, 0]]);
  for (const id of metrics.connectedIds) children.set(id, []);

  while (true) {
    let bestParent = '';
    let bestChild = '';
    let bestScore = -1;
    for (const u of inTree) {
      for (const [v, w] of metrics.undirAdj.get(u)?.entries() ?? []) {
        if (inTree.has(v)) continue;
        const score = w + 0.15 * (metrics.weightedDeg.get(v) ?? 0);
        if (score > bestScore || (score === bestScore && v < bestChild)) {
          bestScore = score;
          bestParent = u;
          bestChild = v;
        }
      }
    }
    if (!bestChild) break;
    inTree.add(bestChild);
    children.get(bestParent)!.push(bestChild);
    depthOf.set(bestChild, (depthOf.get(bestParent) ?? 0) + 1);
  }

  // Sort children deterministically (heaviest subtrees grouped cleanly)
  const leafWeight = new Map<string, number>();
  const computeWeight = (u: string): number => {
    const kids = children.get(u) ?? [];
    if (kids.length === 0) {
      leafWeight.set(u, 1);
      return 1;
    }
    let sum = 0;
    for (const k of kids) sum += computeWeight(k);
    leafWeight.set(u, sum);
    return sum;
  };
  computeWeight(rootId);

  for (const kids of children.values()) {
    kids.sort((a, b) => {
      const wd = (leafWeight.get(b) ?? 1) - (leafWeight.get(a) ?? 1);
      return wd !== 0 ? wd : a.localeCompare(b);
    });
  }

  // Group tree nodes by depth; any unreachable connected components + isolated go to outermost ring
  const maxTreeDepth = Math.max(0, ...Array.from(depthOf.values()));
  const byDepth = new Map<number, string[]>();
  for (const [id, d] of depthOf.entries()) {
    const list = byDepth.get(d) ?? [];
    list.push(id);
    byDepth.set(d, list);
  }

  const detached: string[] = [];
  for (const id of metrics.nodeIds) {
    if (!inTree.has(id)) detached.push(id);
  }

  const minArcSpacing = Math.round((minNodeDistance ?? 125) * spacing);
  const radialStep = Math.round((orbitDistance ?? 320) * spacing);

  const populatedOrbits: ConcentricLayoutResult['populatedOrbits'] = [];
  let prevRadius = 0;
  for (let d = 0; d <= maxTreeDepth; d++) {
    const ids = byDepth.get(d) ?? [];
    if (ids.length === 0) continue;
    let r: number;
    if (d === 0) {
      r = 0;
    } else {
      const minCircum = (ids.length * minArcSpacing) / (2 * Math.PI);
      r = Math.max(prevRadius + radialStep, minCircum);
    }
    populatedOrbits.push({
      levelIndex: d,
      label: d === 0 ? 'Root: Backbone Hub' : `Depth ${d}: Backbone Ring ${d}`,
      shortLabel: d === 0 ? 'Root' : `Depth ${d}`,
      title: d === 0 ? 'Backbone Hub' : `Backbone Ring ${d}`,
      nodeIds: ids,
      radius: r,
    });
    prevRadius = r;
  }

  if (detached.length > 0) {
    const minCircum = (detached.length * minArcSpacing) / (2 * Math.PI);
    const r = Math.max(prevRadius + radialStep, minCircum);
    const d = populatedOrbits.length;
    populatedOrbits.push({
      levelIndex: d,
      label: `Outer: Standalone (${detached.length})`,
      shortLabel: 'Outer',
      title: 'Standalone & Detached',
      nodeIds: detached.sort(),
      radius: r,
    });
  }

  const radiusByDepth = new Map<number, number>();
  for (const orb of populatedOrbits) radiusByDepth.set(orb.levelIndex, orb.radius);

  const nodeAngles = new Map<string, number>();
  const nodeRadii = new Map<string, number>();

  // Assign recursive proportional angular wedges avoiding 12 o'clock (-PI/2)
  const badgeHalf = Math.PI / 14;
  const fullStart = -Math.PI / 2 + badgeHalf;
  const fullSpan = 2 * Math.PI - 2 * badgeHalf;

  const assignWedge = (u: string, startAng: number, spanAng: number) => {
    const d = depthOf.get(u) ?? 0;
    const r = radiusByDepth.get(d) ?? 0;
    nodeRadii.set(u, r);
    nodeAngles.set(u, d === 0 ? 0 : normalizeAngle(startAng + spanAng / 2));

    const kids = children.get(u) ?? [];
    if (kids.length === 0) return;
    const totalW = kids.reduce((acc, k) => acc + (leafWeight.get(k) ?? 1), 0) || 1;
    let cursor = startAng;
    for (const k of kids) {
      const kSpan = (spanAng * (leafWeight.get(k) ?? 1)) / totalW;
      assignWedge(k, cursor, kSpan);
      cursor += kSpan;
    }
  };
  assignWedge(rootId, fullStart, fullSpan);

  // Place detached / isolated nodes equispaced on the outermost ring
  if (detached.length > 0) {
    const outerOrb = populatedOrbits[populatedOrbits.length - 1];
    const slots = getEquispacedSlots(detached.length, outerOrb.radius);
    outerOrb.nodeIds.forEach((id, i) => {
      nodeAngles.set(id, slots[i]);
      nodeRadii.set(id, outerOrb.radius);
    });
  }

  const positions = new Map<string, { x: number; y: number }>();
  for (const id of metrics.nodeIds) {
    const r = nodeRadii.get(id) ?? 0;
    const ang = nodeAngles.get(id) ?? 0;
    positions.set(id, {
      x: Math.round(r * Math.cos(ang)),
      y: Math.round(r * Math.sin(ang)),
    });
  }

  const guides: ConcentricOrbitGuide[] = populatedOrbits
    .filter((o) => o.radius > 0)
    .map((o) => ({
      radius: o.radius,
      label: o.label,
      shortLabel: o.shortLabel,
      title: o.title,
      levelIndex: o.levelIndex,
      count: o.nodeIds.length,
    }));

  return { positions, nodeAngles, nodeRadii, guides, populatedOrbits };
}
