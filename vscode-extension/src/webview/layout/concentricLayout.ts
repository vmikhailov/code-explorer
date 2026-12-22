/**
 * Multi-Tier Concentric Orbital Layout with Edge-Length Minimization,
 * Topological Affinity Ordering, and 12 O'Clock Badge Collision Avoidance.
 */

import {
  MAX_DYNAMIC_ORBITS,
  bucketNodesByDynamicOrbit,
  computeTopologicalOrbitLayers,
} from './topologicalOrbits';

export interface ConcentricNodeInput {
  id: string;
  echelonTier: number;
  kind?: string;
  name?: string;
  displayName?: string;
  domain?: string;
}

export interface ConcentricEdgeInput {
  source: string;
  target: string;
  category?: string;
  count?: number;
}

export interface ConcentricOrbitGuide {
  radius: number;
  label: string;
  shortLabel: string;
  title: string;
  levelIndex: number;
  count: number;
}

export interface DomainSectorGuide {
  id: string;
  domainName: string;
  displayName: string;
  startAngle: number;
  endAngle: number;
  centerAngle: number;
  innerRadius: number;
  outerRadius: number;
  color: string;
  count: number;
  nodeIds: string[];
  isShared?: boolean;
}

export interface ConcentricLayoutResult {
  positions: Map<string, { x: number; y: number }>;
  nodeAngles: Map<string, number>;
  nodeRadii: Map<string, number>;
  guides: ConcentricOrbitGuide[];
  populatedOrbits: Array<{
    levelIndex: number;
    label: string;
    shortLabel: string;
    title: string;
    nodeIds: string[];
    radius: number;
  }>;
  sectors?: DomainSectorGuide[];
}

export interface AutoLayoutSizing {
  spacingFactor: number;
  orbitGapFactor: number;
  orbitDistance: number;
  minOrbitNodeDistance: number;
  baseIconSize: number;
  fontSize: number;
}

export type LayoutDensityPresetId = 'compact' | 'balanced' | 'airy';

export interface LayoutDensityPreset {
  id: LayoutDensityPresetId;
  label: string;
  air: number;
  orbitGap: number;
}

export const LAYOUT_DENSITY_PRESETS: readonly LayoutDensityPreset[] = [
  { id: 'compact', label: 'Compact', air: 0.75, orbitGap: 0.85 },
  { id: 'balanced', label: 'Balanced', air: 1.0, orbitGap: 1.0 },
  { id: 'airy', label: 'Airy', air: 1.3, orbitGap: 1.35 },
] as const;

export interface AutoLayoutSizingOptions {
  /** Overall breathing room multiplier (arc clearance + base spacing). Default 1.0. */
  air?: number;
  /** Dedicated radial ring separation multiplier between concentric orbits. Default 1.0. */
  orbitGap?: number;
  /** Average cross-orbit edge count per inter-orbit corridor for edge-density gap boost. */
  avgCrossEdges?: number;
  /** True when Orbit 0 has internal chords between its own nodes. */
  orbit0HasChords?: boolean;
}

/**
 * Computes a cohesive, viewport-aware set of concentric layout & typography parameters driven
 * cleanly by just two user-facing multipliers: `air` (overall breathing room) and `orbitGap`
 * (dedicated radial ring separation).
 *
 * Guarantees:
 * - Label-safe arc clearance so adjacent node labels never overlap on any ring.
 * - Edge-density-aware radial corridors between rings scaled independently by `orbitGap`.
 * - Crisp, constant on-screen legibility (~11.5px after geometric orbit Fit).
 */
export function computeAutoLayoutSizing(
  visibleNodeCount: number,
  orbitCount: number,
  maxNodesPerOrbit: number,
  hasGroups = false,
  orbitCounts?: number[],
  viewportSize?: { width: number; height: number },
  options?: AutoLayoutSizingOptions
): AutoLayoutSizing {
  const n = Math.max(1, visibleNodeCount);
  const orbits = Math.max(1, orbitCount);
  const maxPerOrbit = Math.max(1, maxNodesPerOrbit);
  const air = Math.max(0.1, Math.min(3.0, options?.air ?? 1.0));
  const orbitGap = Math.max(0.2, Math.min(2.2, options?.orbitGap ?? 1.0));

  // Smooth log interpolation for baseIconSize: 64px (<=4 nodes) -> 36px (>=140 nodes)
  const logMin = Math.log(4);
  const logMax = Math.log(140);
  const t = Math.max(0, Math.min(1, (Math.log(Math.max(4, n)) - logMin) / (logMax - logMin)));
  const baseIconSize = Math.round((64 - t * 28) / 2) * 2; // even px in [36, 64]

  // Account for hexagonal group/cluster frames (~1.31x baseIconSize)
  const renderedNodeSize = hasGroups ? Math.round(baseIconSize * (68 / 52)) : baseIconSize;

  // Label-safe arc clearance scaled smoothly by `air` (down to 0.1x for ultra-compact packing)
  const estLabelW = Math.max(renderedNodeSize * 2.12, hasGroups ? 168 : 114);
  const rawMinArc = Math.max(renderedNodeSize * 2.12, estLabelW) * air;
  const minOrbitNodeDistance = Math.max(24, Math.min(720, Math.round(rawMinArc / 5) * 5));

  // Edge-density-aware radial step scaled independently by `orbitGap`
  const avgCross = Math.max(0, options?.avgCrossEdges ?? 0);
  const densityBoost = Math.min(0.65, Math.sqrt(avgCross) * 0.12);
  const baseRadialMult = orbits <= 3 ? 1.85 : 2.0;
  const rawOrbitDist = renderedNodeSize * (baseRadialMult + densityBoost) * air * orbitGap;
  const orbitDistance = Math.max(30, Math.min(1200, Math.round(rawOrbitDist / 10) * 10));

  // Simulate outer radius R_max matching computeConcentricLayout + computeConcentricOrbitFit,
  // then solve `fontSize` directly for crisp ~11.5px on-screen legibility.
  const counts =
    orbitCounts && orbitCounts.length > 0
      ? orbitCounts
      : Array.from({ length: orbits }, (_, idx) => (idx === 0 ? maxPerOrbit : Math.max(1, Math.round(n / orbits))));
  let prevR = 0;
  counts.forEach((cnt, idx) => {
    const minCircR = (cnt * minOrbitNodeDistance) / (2 * Math.PI);
    const minHollow = (options?.orbit0HasChords ? renderedNodeSize * 2.1 : renderedNodeSize * 1.45) * air;
    const r =
      idx === 0
        ? cnt <= 1
          ? 0
          : Math.max(minHollow, minCircR)
        : Math.max(prevR + orbitDistance, minCircR);
    prevR = r;
  });

  const vpW = viewportSize && viewportSize.width > 200 ? viewportSize.width : 960;
  const vpH = viewportSize && viewportSize.height > 200 ? viewportSize.height : 820;
  const nodeMargin = Math.max(88, Math.round(baseIconSize * 1.55));
  const halfExtent = Math.max(prevR + nodeMargin, 140);
  const avail = Math.max(120, Math.min(vpW, vpH) - 96);
  const estimatedFitZoom = Math.max(0.16, Math.min(1.35, avail / (2 * halfExtent)));

  // Target ~17.7px on small graphs tapering gently to ~15.6px on dense 100+ node graphs
  const targetScreenPx = 17.7 - t * 2.1;
  const maxFontForIcon = Math.min(36, Math.max(17, Math.round(baseIconSize * 0.54)));
  const rawFont = Math.round(targetScreenPx / estimatedFitZoom);
  const fontSize = Math.max(15, Math.min(maxFontForIcon, rawFont));

  // Spacing multiplier returned as 1.0 because `air` and `orbitGap` are already baked directly into
  // `minOrbitNodeDistance` and `orbitDistance` (preventing double-scaling inside layouts).
  return { spacingFactor: 1.0, orbitGapFactor: orbitGap, orbitDistance, minOrbitNodeDistance, baseIconSize, fontSize };
}

export const ORBIT_TITLES: Record<number, string> = {
  0: 'Applications & Clients',
  1: 'First Echelon (Gateway Facing Services)',
  2: 'Message Topics & Queues (Pub/Sub & RabbitMQ)',
  3: 'Second Echelon (Internal Domain Services & Workers)',
  4: 'External Services & Libraries',
  5: 'Databases & Storage',
  6: 'Databases & Storage',
};

export const ORBIT_NAMES: Record<number, string> = {
  0: 'Orbit 0: Applications & Clients',
  1: 'Orbit 1: First Echelon (Gateway Facing Services)',
  2: 'Orbit 2: Message Topics & Queues (Pub/Sub & RabbitMQ)',
  3: 'Orbit 3: Second Echelon (Internal Domain Services & Workers)',
  4: 'Orbit 4: External Services & Libraries',
  5: 'Orbit 5: Databases & Storage',
  6: 'Orbit 6: Databases & Storage',
};

export function normRad(a: number): number {
  return ((a % (2 * Math.PI)) + 2 * Math.PI) % (2 * Math.PI);
}

export function normalizeAngle(a: number): number {
  let ang = a % (2 * Math.PI);
  if (ang <= -Math.PI) ang += 2 * Math.PI;
  if (ang > Math.PI) ang -= 2 * Math.PI;
  return ang;
}

export function circularMean(items: Array<{ angle: number; weight: number }>): number {
  if (items.length === 0) return 0;
  let s = 0;
  let c = 0;
  for (const item of items) {
    s += Math.sin(item.angle) * item.weight;
    c += Math.cos(item.angle) * item.weight;
  }
  if (Math.hypot(s, c) < 1e-6) return 0;
  return Math.atan2(s, c);
}

export function cleanEntityToken(id: string): string {
  let t = id.toLowerCase();
  for (const prefix of [
    'domain:',
    'ws:db:relational:postgresql:',
    'ws:db:analytics:bigquery:',
    'ws:db:cache:',
    'ws:db:relational:mysql:',
    'ws:db:analytics:clickhouse:',
    'ws:top:rabbitmq:',
    'ws:top:gcp:',
  ]) {
    if (t.startsWith(prefix)) {
      t = t.slice(prefix.length);
    }
  }
  for (const prefix of ['internal-service-', 'integration-service-', 'internal-', 'service-', 'cli-']) {
    if (t.startsWith(prefix)) {
      t = t.slice(prefix.length);
    }
  }
  for (const suffix of ['-service', '-worker', '-topic']) {
    if (t.endsWith(suffix)) {
      t = t.slice(0, -suffix.length);
    }
  }
  return t;
}

/**
 * Computes deterministic, invariant architectural echelon tiers (0..5) on the complete architecture graph.
 */
function isEntryPointKind(kind: string): boolean {
  return (
    kind === 'App' ||
    kind === 'FrontendApp' ||
    kind === 'Ingress' ||
    kind === 'CliTool' ||
    kind === 'EntryPoint'
  );
}

function isServiceOrClusterKind(kind: string): boolean {
  return kind === 'Service' || kind === 'Group';
}

function isTableOrDataObjectKind(kind: string): boolean {
  return (
    kind === 'Table' ||
    kind === 'Procedure' ||
    kind === 'DataSet' ||
    kind === 'DbSchema'
  );
}

function isDatabaseOrStorageKind(kind: string): boolean {
  return (
    kind === 'Database' ||
    kind === 'Cache' ||
    kind === 'Storage'
  );
}

function isExternalOrLibraryKind(kind: string): boolean {
  return (
    kind === 'ExternalService' ||
    kind === 'CloudService' ||
    kind === 'Cloud' ||
    kind === 'CloudResource' ||
    kind === 'Library' ||
    kind === 'SharedLibrary'
  );
}

function computeTopologicalEchelonsInternal(
  allNodes: Array<{ id: string; kind: string; displayName?: string; explicitTier?: number }>,
  rawEdges: Array<{ source: string; target: string; category?: string; kind?: string }>
): {
  echelonMap: Map<string, number>;
  rawDepthById: Map<string, number>;
  dbTier: number;
  extTier: number;
} {
  const coreNodes = allNodes.filter(
    (n) =>
      !isTableOrDataObjectKind(n.kind) &&
      !isDatabaseOrStorageKind(n.kind) &&
      !isExternalOrLibraryKind(n.kind)
  );
  const coreIds = new Set(coreNodes.map((n) => n.id));
  // Detect ubiquitous foundation libraries purely by fan-in (>= max(4, 25% of core workloads))
  // and split them onto their own orbit between service libraries and databases whenever both exist.
  const workloadCount = coreNodes.filter((n) => n.kind !== 'Topic').length;
  const foundationThreshold = Math.max(4, Math.ceil(workloadCount * 0.25));
  const libCallers = new Map<string, Set<string>>();
  for (const e of rawEdges) {
    if (e.source === e.target) continue;
    let set = libCallers.get(e.target);
    if (!set) {
      set = new Set<string>();
      libCallers.set(e.target, set);
    }
    set.add(e.source);
  }
  const foundationLibIds = new Set<string>();
  let hasNonFoundationExt = false;
  for (const n of allNodes) {
    if (n.explicitTier !== undefined) continue;
    if (n.kind === 'Library' || n.kind === 'SharedLibrary') {
      const fanIn = libCallers.get(n.id)?.size ?? 0;
      if (fanIn >= foundationThreshold) {
        foundationLibIds.add(n.id);
      } else {
        hasNonFoundationExt = true;
      }
    } else if (isExternalOrLibraryKind(n.kind)) {
      hasNonFoundationExt = true;
    }
  }
  const splitFoundationOrbit = foundationLibIds.size > 0 && hasNonFoundationExt;

  const hasTable = allNodes.some((n) => isTableOrDataObjectKind(n.kind));
  const hasDb = allNodes.some((n) => isDatabaseOrStorageKind(n.kind));
  const hasExt = allNodes.some((n) => isExternalOrLibraryKind(n.kind));
  const reservedTail =
    (hasTable ? 1 : 0) + (hasDb ? 1 : 0) + (hasExt ? 1 : 0) + (splitFoundationOrbit ? 1 : 0);
  const maxCoreOrbits = Math.max(1, MAX_DYNAMIC_ORBITS - reservedTail);

  const coreEdges: Array<{ source: string; target: string }> = [];
  for (const e of rawEdges) {
    if (
      e.source !== e.target &&
      coreIds.has(e.source) &&
      coreIds.has(e.target) &&
      (!e.category ||
        e.category === 'service_call' ||
        e.category === 'messaging' ||
        e.category === 'dependency' ||
        e.category === 'library')
    ) {
      coreEdges.push({ source: e.source, target: e.target });
    }
  }

  const pinnedRootIds = new Set<string>();
  for (const n of coreNodes) {
    if (isEntryPointKind(n.kind)) {
      pinnedRootIds.add(n.id);
    }
  }
  const hasEntryPoints = pinnedRootIds.size > 0;

  let orbitById: Map<string, number>;
  let rawDepthById: Map<string, number>;
  let maxOrbit: number;

  if (hasEntryPoints) {
    // Partition core nodes into entrypoint-reachable vs background/unreachable subgraphs.
    // Within the entrypoint-reachable subgraph, use hop-distance layering from Orbit 0 so
    // horizontal calls between peers on the same orbit (e.g. fe -> bundle, fe -> rule-configurator,
    // bundle -> rule-configurator) stay on the same orbit instead of pushing direct fe targets outward.
    const adj = new Map<string, string[]>();
    for (const id of coreIds) adj.set(id, []);
    for (const e of coreEdges) {
      adj.get(e.source)!.push(e.target);
    }
    const reachDepth = new Map<string, number>();
    const bfsQueue: string[] = [];
    for (const rootId of Array.from(pinnedRootIds).sort()) {
      reachDepth.set(rootId, 0);
      bfsQueue.push(rootId);
    }
    let qHead = 0;
    while (qHead < bfsQueue.length) {
      const curr = bfsQueue[qHead++];
      const nextD = (reachDepth.get(curr) ?? 0) + 1;
      for (const nxt of adj.get(curr) ?? []) {
        if (!reachDepth.has(nxt)) {
          reachDepth.set(nxt, nextD);
          bfsQueue.push(nxt);
        }
      }
    }

    const unreachableNodes = coreNodes.filter((n) => !reachDepth.has(n.id));
    const maxReachOrbits =
      unreachableNodes.length === 0 ? maxCoreOrbits : Math.max(2, maxCoreOrbits - 1);

    let maxRawReachDepth = 0;
    for (const d of reachDepth.values()) {
      if (d > maxRawReachDepth) maxRawReachDepth = d;
    }
    const compressReach = (d: number): number => {
      if (maxRawReachDepth + 1 <= maxReachOrbits) return d;
      if (maxReachOrbits <= 1) return 0;
      if (d <= 0) return 0;
      if (d >= maxRawReachDepth) return maxReachOrbits - 1;
      return 1 + Math.floor(((d - 1) * (maxReachOrbits - 2)) / (maxRawReachDepth - 1));
    };

    orbitById = new Map<string, number>();
    rawDepthById = new Map<string, number>();
    maxOrbit = 0;
    for (const [id, rawD] of reachDepth.entries()) {
      const orb = compressReach(rawD);
      orbitById.set(id, orb);
      rawDepthById.set(id, rawD);
      if (orb > maxOrbit) maxOrbit = orb;
    }

    if (unreachableNodes.length > 0) {
      const unreachSet = new Set(unreachableNodes.map((n) => n.id));
      const unreachEdges = coreEdges.filter((e) => unreachSet.has(e.source) && unreachSet.has(e.target));
      const bgStartOrbit = Math.min(maxCoreOrbits - 1, Math.max(2, maxOrbit + 1));
      const maxBgOrbits = Math.max(1, maxCoreOrbits - bgStartOrbit);
      const bgRes = computeTopologicalOrbitLayers(
        unreachableNodes.map((n) => n.id),
        unreachEdges,
        maxBgOrbits
      );

      for (const [id, bgOrb] of bgRes.orbitById.entries()) {
        const finalOrb = Math.min(maxCoreOrbits - 1, bgStartOrbit + bgOrb);
        orbitById.set(id, finalOrb);
        rawDepthById.set(id, bgStartOrbit + (bgRes.rawDepthById.get(id) ?? bgOrb));
        if (finalOrb > maxOrbit) maxOrbit = finalOrb;
      }
    }
  } else {
    const hasNonTopicCore = coreNodes.some((n) => n.kind !== 'Topic');
    const topicMinDepth = new Map<string, number>();
    if (hasNonTopicCore && maxCoreOrbits > 1) {
      for (const n of coreNodes) {
        if (n.kind === 'Topic') {
          topicMinDepth.set(n.id, 1);
        }
      }
    }
    const res = computeTopologicalOrbitLayers(
      coreNodes.map((n) => n.id),
      coreEdges,
      maxCoreOrbits,
      topicMinDepth.size > 0 ? { minDepthById: topicMinDepth } : undefined
    );
    orbitById = res.orbitById;
    rawDepthById = res.rawDepthById;
    maxOrbit = res.maxOrbit;
  }

  // Tail order from inner to outer:
  // Service Libraries & Externals -> Foundation Libraries (if split) -> Tables -> Databases & Storage (outermost)
  const extTier = coreNodes.length === 0 ? 0 : Math.min(MAX_DYNAMIC_ORBITS - 1, maxOrbit + 1);
  const foundationTier = splitFoundationOrbit
    ? Math.min(MAX_DYNAMIC_ORBITS - 1, extTier + 1)
    : extTier;
  const lastLibOrExtTier = splitFoundationOrbit ? foundationTier : extTier;
  const tableTier =
    coreNodes.length === 0 && !hasExt
      ? 0
      : Math.min(MAX_DYNAMIC_ORBITS - 1, hasExt ? lastLibOrExtTier + 1 : maxOrbit + 1);
  const dbTier =
    coreNodes.length === 0 && !hasExt && !hasTable
      ? 0
      : Math.min(
          MAX_DYNAMIC_ORBITS - 1,
          hasTable ? tableTier + 1 : hasExt ? lastLibOrExtTier + 1 : maxOrbit + 1
        );

  const echelonMap = new Map<string, number>();
  for (const n of allNodes) {
    if (n.explicitTier !== undefined) {
      echelonMap.set(n.id, Math.max(0, Math.min(MAX_DYNAMIC_ORBITS - 1, n.explicitTier)));
    } else if (isTableOrDataObjectKind(n.kind)) {
      echelonMap.set(n.id, tableTier);
    } else if (isDatabaseOrStorageKind(n.kind)) {
      echelonMap.set(n.id, dbTier);
    } else if (splitFoundationOrbit && foundationLibIds.has(n.id)) {
      echelonMap.set(n.id, foundationTier);
    } else if (isExternalOrLibraryKind(n.kind)) {
      echelonMap.set(n.id, extTier);
    } else {
      echelonMap.set(n.id, orbitById.get(n.id) ?? 0);
    }
  }

  return { echelonMap, rawDepthById, dbTier, extTier };
}

export function computeEchelonTiers(
  allNodes: Array<{ id: string; kind: string; explicitTier?: number }>,
  rawEdges: Array<{ source: string; target: string; category?: string; kind?: string }>
): Map<string, number> {
  return computeTopologicalEchelonsInternal(allNodes, rawEdges).echelonMap;
}

/**
 * Computes human-readable explainability reasons ("why is this node in this tier?")
 * for each node in the architecture graph.
 */
export function computeEchelonTierReasons(
  allNodes: Array<{ id: string; kind: string; displayName?: string; explicitTier?: number }>,
  rawEdges: Array<{ source: string; target: string; category?: string; kind?: string }>
): Map<string, string> {
  const { echelonMap, rawDepthById, dbTier, extTier } = computeTopologicalEchelonsInternal(
    allNodes,
    rawEdges
  );

  const nameById = new Map<string, string>();
  for (const n of allNodes) {
    nameById.set(n.id, n.displayName || n.id);
  }
  const parentById = new Map<string, string>();
  for (const e of rawEdges) {
    if (
      e.source !== e.target &&
      (!e.category || e.category === 'service_call' || e.category === 'messaging')
    ) {
      const sd = rawDepthById.get(e.source);
      const td = rawDepthById.get(e.target);
      if (sd !== undefined && td !== undefined && sd + 1 === td && !parentById.has(e.target)) {
        parentById.set(e.target, nameById.get(e.source) || e.source);
      }
    }
  }

  const reasons = new Map<string, string>();
  for (const n of allNodes) {
    const tier = echelonMap.get(n.id) ?? 0;
    if (isDatabaseOrStorageKind(n.kind)) {
      reasons.set(n.id, `Persistence data store / schema resource (Orbit ${dbTier})`);
    } else if (isExternalOrLibraryKind(n.kind)) {
      reasons.set(
        n.id,
        n.kind === 'Library' || n.kind === 'SharedLibrary'
          ? `Shared code library referenced across services (Orbit ${extTier})`
          : `External third-party or cloud service dependency (Orbit ${extTier})`
      );
    } else {
      const rawDepth = rawDepthById.get(n.id) ?? 0;
      if (rawDepth === 0) {
        reasons.set(
          n.id,
          isEntryPointKind(n.kind)
            ? `Entrypoint / topological root (Orbit ${tier})`
            : `Topological root ${n.kind} (in-degree 0, Orbit ${tier})`
        );
      } else {
        const callerName = parentById.get(n.id);
        reasons.set(
          n.id,
          callerName
            ? `Topological depth ${rawDepth} via ${callerName} (Orbit ${tier})`
            : `Topological depth ${rawDepth} along longest dependency chain (Orbit ${tier})`
        );
      }
    }
  }

  return reasons;
}

/**
 * Optimizes the assignment of `nodeIds` onto a fixed set of `slotAngles` on an orbit of radius `orbitRadius`
 * to strictly minimize total weighted Euclidean link length (both inter-orbit links to already-placed nodes
 * and intra-orbit links between nodes on the same ring), while preserving the exact slot angles (equispacing).
 */
export function optimizeSlotAssignment(
  nodeIds: string[],
  slotAngles: number[],
  orbitRadius: number,
  nodeAngles: Map<string, number>,
  nodeRadii: Map<string, number>,
  graphAdj: Map<string, Array<{ neighborId: string; weight: number }>>,
  preserveInitialOrder = false,
  blockIdByNode?: Map<string, string>
): void {
  const N = nodeIds.length;
  if (N === 0 || slotAngles.length === 0) return;
  if (N === 1) {
    nodeAngles.set(nodeIds[0], slotAngles[0]);
    nodeRadii.set(nodeIds[0], orbitRadius);
    return;
  }

  const slotSet = new Set(nodeIds);
  const posOfSlot = slotAngles.map((ang) => ({
    x: orbitRadius * Math.cos(ang),
    y: orbitRadius * Math.sin(ang),
  }));

  const extNeighbors = new Map<string, Array<{ x: number; y: number; weight: number }>>();
  const intEdges: Array<{ u: string; v: string; weight: number }> = [];

  for (let i = 0; i < N; i++) {
    const u = nodeIds[i];
    const ext: Array<{ x: number; y: number; weight: number }> = [];
    for (const { neighborId: v, weight } of graphAdj.get(u) || []) {
      if (slotSet.has(v)) {
        if (u < v) intEdges.push({ u, v, weight });
      } else if (nodeAngles.has(v)) {
        const rV = nodeRadii.get(v) ?? orbitRadius;
        const aV = nodeAngles.get(v)!;
        if (rV > 0) {
          const degV = Math.max(1, (graphAdj.get(v) || []).length);
          const hubDamp = 1 / Math.sqrt(degV);
          const dirBoost = rV < orbitRadius ? 2.2 : rV > orbitRadius ? 0.65 : 1.0;
          ext.push({ x: rV * Math.cos(aV), y: rV * Math.sin(aV), weight: weight * hubDamp * dirBoost });
        }
      }
    }
    extNeighbors.set(u, ext);
  }

  const extCost = (u: string, s: number): number => {
    const p = posOfSlot[s];
    let cost = 0;
    for (const nbr of extNeighbors.get(u) || []) {
      cost += nbr.weight * Math.hypot(p.x - nbr.x, p.y - nbr.y);
    }
    return cost;
  };

  let assignment: string[];
  if (preserveInitialOrder) {
    assignment = [...nodeIds];
  } else {
    const connected: string[] = [];
    const disconnected: string[] = [];
    const ideal = new Map<string, number>();

    for (const u of nodeIds) {
      const nbrs = (graphAdj.get(u) || []).filter(
        (n) => !slotSet.has(n.neighborId) && nodeAngles.has(n.neighborId) && (nodeRadii.get(n.neighborId) ?? 1) > 0
      );
      if (nbrs.length > 0) {
        ideal.set(
          u,
          circularMean(nbrs.map((n) => ({ angle: nodeAngles.get(n.neighborId)!, weight: n.weight })))
        );
        connected.push(u);
      } else {
        disconnected.push(u);
      }
    }

    if (connected.length > 0 && disconnected.length > 0) {
      const meanConn = circularMean(connected.map((u) => ({ angle: ideal.get(u)!, weight: 1 })));
      const opp = normalizeAngle(meanConn + Math.PI);
      disconnected.forEach((u, i) => {
        ideal.set(u, normalizeAngle(opp + (i - (disconnected.length - 1) / 2) * 0.08));
      });
    } else {
      disconnected.forEach((u, i) => {
        ideal.set(u, slotAngles[i % slotAngles.length]);
      });
    }

    const startAng = slotAngles[0];
    const toUnrolled = (ang: number): number => {
      let rel = (ang - startAng) % (2 * Math.PI);
      if (rel < 0) rel += 2 * Math.PI;
      return rel;
    };

    assignment = [...nodeIds].sort((a, b) => toUnrolled(ideal.get(a) ?? 0) - toUnrolled(ideal.get(b) ?? 0));
  }

  const slotOfNode = new Map<string, number>();
  assignment.forEach((u, s) => slotOfNode.set(u, s));

  const intAdj = new Map<string, Array<{ peer: string; weight: number }>>();
  for (const u of nodeIds) {
    intAdj.set(u, []);
  }
  for (const e of intEdges) {
    intAdj.get(e.u)!.push({ peer: e.v, weight: e.weight });
    intAdj.get(e.v)!.push({ peer: e.u, weight: e.weight });
  }

  const slotDist = (sA: number, sB: number): number => {
    const pA = posOfSlot[sA];
    const pB = posOfSlot[sB];
    return Math.hypot(pA.x - pB.x, pA.y - pB.y);
  };

  // O(deg(u) + deg(v)) incremental cost delta for swapping slots i and j
  const swapCostDelta = (i: number, j: number): number => {
    const u = assignment[i];
    const v = assignment[j];
    let delta = extCost(u, j) + extCost(v, i) - extCost(u, i) - extCost(v, j);

    for (const { peer, weight } of intAdj.get(u) || []) {
      if (peer === v) continue;
      const sPeer = slotOfNode.get(peer)!;
      delta += weight * (slotDist(j, sPeer) - slotDist(i, sPeer));
    }
    for (const { peer, weight } of intAdj.get(v) || []) {
      if (peer === u) continue;
      const sPeer = slotOfNode.get(peer)!;
      delta += weight * (slotDist(i, sPeer) - slotDist(j, sPeer));
    }
    return delta;
  };

  // Iterative 2-opt pairwise slot swap using O(deg) delta updates.
  // For large rings (N > 80), skip O(N^2 * deg) swaps and rely on the O(N log N) barycentric sort
  // so 500+ node layouts complete in milliseconds instead of freezing the UI thread.
  const maxIter = N > 80 ? 0 : N > 40 ? 12 : 40;
  let improved = true;
  let iter = 0;
  while (improved && iter < maxIter) {
    improved = false;
    iter++;
    for (let i = 0; i < N; i++) {
      for (let j = i + 1; j < N; j++) {
        if (blockIdByNode) {
          const bi = blockIdByNode.get(assignment[i]);
          const bj = blockIdByNode.get(assignment[j]);
          if ((bi !== undefined || bj !== undefined) && bi !== bj) continue;
        }
        if (swapCostDelta(i, j) < -1e-4) {
          const u = assignment[i];
          const v = assignment[j];
          assignment[i] = v;
          assignment[j] = u;
          slotOfNode.set(v, i);
          slotOfNode.set(u, j);
          improved = true;
        }
      }
    }
  }

  for (let s = 0; s < N; s++) {
    nodeAngles.set(assignment[s], slotAngles[s]);
    nodeRadii.set(assignment[s], orbitRadius);
  }
}

/**
 * 1D Circular relaxation with strict monotonic separation delta and
 * 12 o'clock (-90°) badge exclusion zone avoidance.
 */
export function relaxOrbitWithBadgeExclusion(
  nodeIds: string[],
  idealAngles: Map<string, number>,
  radius: number,
  minArcSpacing: number,
  spreadFactor = 0.0
): Map<string, number> {
  const N = nodeIds.length;
  const result = new Map<string, number>();
  if (N === 0) return result;

  const badgeHalfAngle = Math.max(Math.PI / 15, 70 / Math.max(1, radius));
  const badgeCenter = -Math.PI / 2;
  const badgeMin = badgeCenter - badgeHalfAngle;
  const badgeMax = badgeCenter + badgeHalfAngle;

  if (N === 1) {
    const ideal = idealAngles.get(nodeIds[0]) ?? 0.0;
    let normIdeal = normalizeAngle(ideal);
    if (normIdeal >= badgeMin && normIdeal <= badgeMax) {
      normIdeal = Math.PI / 2; // Snap to 6 o'clock (opposite to badge)
    }
    result.set(nodeIds[0], normIdeal);
    return result;
  }

  const availableSpan = 2 * Math.PI - 2 * badgeHalfAngle;
  const evenDelta = availableSpan / N;
  const minDelta = Math.min(evenDelta, minArcSpacing / Math.max(1, radius));
  const clampedSpread = Math.max(0, Math.min(1, spreadFactor));
  const delta = minDelta + (evenDelta - minDelta) * clampedSpread;

  const toUnrolled = (ang: number): number => {
    let rel = (ang - badgeMax) % (2 * Math.PI);
    if (rel < 0) rel += 2 * Math.PI;
    if (rel > availableSpan) {
      const distToStart = 2 * Math.PI - rel;
      const distToEnd = rel - availableSpan;
      rel = distToStart < distToEnd ? 0 : availableSpan;
    }
    return rel;
  };

  const sortedNodes = [...nodeIds].sort((a, b) => {
    const uA = toUnrolled(idealAngles.get(a) ?? 0.0);
    const uB = toUnrolled(idealAngles.get(b) ?? 0.0);
    return uA - uB;
  });

  const ideals = sortedNodes.map((nid) => toUnrolled(idealAngles.get(nid) ?? 0.0));
  const angles = [...ideals];

  // Enforce strict circular wrap-around separation between the last node and the first node!
  // Without this, angles[N - 1] and angles[0] + 2*PI can sit right on top of each other when the badge gap is small.
  const wrapDelta = Math.max(0, delta - 2 * badgeHalfAngle);
  const maxSpan = availableSpan - wrapDelta;

  // Monotonic forward separation
  for (let i = 1; i < N; i++) {
    if (angles[i] < angles[i - 1] + delta) {
      angles[i] = angles[i - 1] + delta;
    }
  }

  const span = angles[N - 1] - angles[0];
  if (span > maxSpan || angles[N - 1] > availableSpan) {
    // If we have enough room in maxSpan, compress backward from the end while keeping >= delta between all adjacent pairs
    if ((N - 1) * delta <= maxSpan) {
      angles[N - 1] = Math.min(angles[N - 1], angles[0] + maxSpan, availableSpan);
      for (let i = N - 2; i >= 0; i--) {
        if (angles[i] > angles[i + 1] - delta) {
          angles[i] = angles[i + 1] - delta;
        }
      }
      if (angles[0] < 0) {
        const shiftRight = -angles[0];
        for (let i = 0; i < N; i++) angles[i] += shiftRight;
      }
    } else {
      const step = availableSpan / N;
      const start = (availableSpan - (N - 1) * step) / 2;
      for (let i = 0; i < N; i++) {
        angles[i] = start + i * step;
      }
    }
  } else {
    const idealAvg = ideals.reduce((s, v) => s + v, 0) / N;
    const actualAvg = angles.reduce((s, v) => s + v, 0) / N;
    let shift = idealAvg - actualAvg;
    const minShift = -angles[0];
    const maxShift = availableSpan - angles[N - 1];
    shift = Math.max(minShift, Math.min(maxShift, shift));
    for (let i = 0; i < N; i++) {
      angles[i] += shift;
    }
  }

  for (let i = 0; i < N; i++) {
    result.set(sortedNodes[i], normalizeAngle(badgeMax + angles[i]));
  }
  return result;
}

/**
 * Optimizes the permutation of concentric orbits to minimize total radial edge lengths
 * while anchoring Ingress at Orbit 0 (center) if present.
 * Uses exact exhaustive evaluation across intermediate tier permutations (k! <= 120, completes in < 0.1ms).
 */
export function optimizeOrbitPermutation(
  populatedTiers: number[],
  orbitBuckets: Record<number, string[]>,
  weightedEdges: Array<{ sourceTier: number; targetTier: number; weight: number }>,
  spacing = 1.0,
  orbitDistance?: number,
  minNodeDistance?: number
): number[] {
  if (populatedTiers.length <= 2) {
    return populatedTiers;
  }

  // Anchor Ingress (Tier 0) at center (Orbit 0), and Databases & External Services (Tier 4 / 5) at outer periphery
  const hasIngress = populatedTiers.includes(0);
  const fixedPrefix: number[] = hasIngress ? [0] : [];
  const outerTiers = populatedTiers.filter((t) => t === 4 || t === 5);
  const fixedSuffix: number[] = outerTiers.length > 0 ? outerTiers : [];
  const permutableTiers = populatedTiers.filter((t) => t !== 0 && t !== 4 && t !== 5);

  if (permutableTiers.length <= 1) {
    return [...fixedPrefix, ...permutableTiers, ...fixedSuffix];
  }

  function getPermutations<T>(arr: T[]): T[][] {
    if (arr.length <= 1) return [arr];
    const res: T[][] = [];
    for (let i = 0; i < arr.length; i++) {
      const current = arr[i];
      const remaining = arr.slice(0, i).concat(arr.slice(i + 1));
      for (const p of getPermutations(remaining)) {
        res.push([current, ...p]);
      }
    }
    return res;
  }

  const allPerms = getPermutations(permutableTiers);

  const minArcSpacing = Math.round((minNodeDistance ?? 125) * spacing);
  const radialStep = Math.round((orbitDistance ?? 320) * spacing);

  let bestPerm = [...fixedPrefix, ...permutableTiers, ...fixedSuffix];
  let bestCost = Infinity;

  for (const perm of allPerms) {
    const candidateOrder = [...fixedPrefix, ...perm, ...fixedSuffix];

    const tierRadii = new Map<number, number>();
    let prevRadius = 0;
    candidateOrder.forEach((tier, idx) => {
      const count = orbitBuckets[tier]?.length || 0;
      let r: number;
      if (idx === 0) {
        r = count <= 1 ? 0 : Math.max(Math.round(100 * spacing), (count * minArcSpacing) / (2 * Math.PI));
      } else {
        const minCircumRadius = (count * minArcSpacing) / (2 * Math.PI);
        r = Math.max(prevRadius + radialStep, minCircumRadius);
      }
      tierRadii.set(tier, r);
      prevRadius = r;
    });

    let cost = 0;
    for (const edge of weightedEdges) {
      const rS = tierRadii.get(edge.sourceTier) ?? 0;
      const rT = tierRadii.get(edge.targetTier) ?? 0;
      cost += edge.weight * Math.abs(rS - rT);
    }

    if (cost < bestCost) {
      bestCost = cost;
      bestPerm = candidateOrder;
    }
  }

  return bestPerm;
}

/**
 * Complete concentric layout pipeline:
 * - Multi-tier orbital echelon bucketing
 * - Optimal orbit permutation to minimize radial edge spans (anchoring Ingress at center)
 * - Collision-free radius calculation
 * - Multi-pass circular barycentric alignment to minimize chord lengths
 * - 12 o'clock badge collision avoidance
 */
export function computeConcentricLayout(
  visibleNodes: ConcentricNodeInput[],
  visibleEdges: ConcentricEdgeInput[],
  spacing = 1.0,
  customOrbitOrder?: number[],
  orbitDistance?: number,
  minNodeDistance?: number,
  customOrbitTitles?: Record<number, string>
): ConcentricLayoutResult {
  const { orbitBuckets, effectiveOrder } = bucketNodesByDynamicOrbit(visibleNodes, customOrbitOrder);

  const populatedOrbits: Array<{
    levelIndex: number;
    label: string;
    shortLabel: string;
    title: string;
    nodeIds: string[];
    radius: number;
  }> = [];

  let displayIdx = 0;
  for (const idx of effectiveOrder) {
    const title = customOrbitTitles?.[idx] || ORBIT_TITLES[idx] || `Layer ${idx}`;
    const shortLabel = `Orbit ${displayIdx}`;
    populatedOrbits.push({
      levelIndex: idx,
      label: `${shortLabel}: ${title}`,
      shortLabel,
      title,
      nodeIds: orbitBuckets.get(idx) ?? [],
      radius: 0,
    });
    displayIdx++;
  }

  const minArcSpacing = Math.round((minNodeDistance ?? 125) * spacing);
  const baseRadialStep = Math.round((orbitDistance ?? 320) * spacing);

  // Measure internal Orbit 0 chords & per-ring cross-orbit edge density so denser corridors
  // automatically receive extra radial breathing room.
  const nodeOrbitIdxMap = new Map<string, number>();
  populatedOrbits.forEach((o, idx) => {
    for (const id of o.nodeIds) nodeOrbitIdxMap.set(id, idx);
  });
  let orbit0InternalChords = 0;
  const crossEdgesByRing = new Array<number>(populatedOrbits.length).fill(0);
  for (const e of visibleEdges) {
    const oi = nodeOrbitIdxMap.get(e.source);
    const oj = nodeOrbitIdxMap.get(e.target);
    if (oi === undefined || oj === undefined) continue;
    if (oi === 0 && oj === 0 && e.source !== e.target) orbit0InternalChords++;
    if (oi !== oj) crossEdgesByRing[Math.max(oi, oj)] += 1;
  }

  let prevRadius = 0;
  populatedOrbits.forEach((orbit, idx) => {
    const count = orbit.nodeIds.length;
    let r: number;
    if (idx === 0) {
      if (count <= 1) {
        r = 0;
      } else {
        const minHollow = orbit0InternalChords > 0
          ? Math.max(Math.round(135 * spacing), Math.round(minArcSpacing * 1.05))
          : Math.round(100 * spacing);
        r = Math.max(minHollow, (count * minArcSpacing) / (2 * Math.PI));
      }
    } else {
      const minCircumRadius = (count * minArcSpacing) / (2 * Math.PI);
      const edgeDensityFactor = 1.0 + Math.min(0.32, Math.sqrt(crossEdgesByRing[idx]) * 0.055);
      const radialStep = Math.round(baseRadialStep * edgeDensityFactor);
      r = Math.max(prevRadius + radialStep, minCircumRadius);
    }
    orbit.radius = r;
    prevRadius = r;
  });

  // Graph adjacency with dedicated token match bonus
  const graphAdj = new Map<string, Array<{ neighborId: string; weight: number }>>();
  for (const e of visibleEdges) {
    const s = e.source;
    const t = e.target;
    if (!s || !t) continue;
    const cat = e.category || '';
    const count = e.count || 1;
    const sTok = cleanEntityToken(s);
    const tTok = cleanEntityToken(t);
    let bonus = 0;
    if (sTok && tTok && (sTok === tTok || sTok.includes(tTok) || tTok.includes(sTok))) {
      bonus = 30;
    }
    const weight =
      (cat === 'service_call' ? 3 * count : cat === 'database' || cat === 'messaging' ? 2 * count : count) + bonus;

    if (!graphAdj.has(s)) graphAdj.set(s, []);
    if (!graphAdj.has(t)) graphAdj.set(t, []);
    graphAdj.get(s)!.push({ neighborId: t, weight });
    graphAdj.get(t)!.push({ neighborId: s, weight });
  }

  const nodeAngles = new Map<string, number>();
  const nodeRadii = new Map<string, number>();
  populatedOrbits.forEach((orbit) => {
    orbit.nodeIds.forEach((id) => nodeRadii.set(id, orbit.radius));
  });

  // Find first ring with R > 0
  let firstNonZeroRingIdx = -1;
  for (let idx = 0; idx < populatedOrbits.length; idx++) {
    if (populatedOrbits[idx].radius > 0) {
      firstNonZeroRingIdx = idx;
      break;
    }
  }

  // Seed innermost non-zero radius ring
  if (firstNonZeroRingIdx !== -1) {
    const firstOrbit = populatedOrbits[firstNonZeroRingIdx];
    const oNodes = firstOrbit.nodeIds;
    const orderedFirst = optimizeOrbit0Order(oNodes, visibleEdges);

    const N = orderedFirst.length;
    const badgeHalf = Math.max(Math.PI / 15, 70 / Math.max(1, firstOrbit.radius));
    const available = 2 * Math.PI - 2 * badgeHalf;
    const step = available / N;
    const startAngle = -Math.PI / 2 + badgeHalf + step / 2;
    const slots = orderedFirst.map((_, i) => normalizeAngle(startAngle + i * step));

    // When 2-opt already found a low-crossing circular order on Orbit 0, assign directly;
    // otherwise refine with slot assignment.
    if (oNodes.length >= 4 && oNodes.length <= 40 && orbit0InternalChords > 0) {
      orderedFirst.forEach((id, i) => nodeAngles.set(id, slots[i]));
    } else {
      optimizeSlotAssignment(orderedFirst, slots, firstOrbit.radius, nodeAngles, nodeRadii, graphAdj, true);
    }
  }

  // Center ring (R = 0)
  if (populatedOrbits.length > 0 && populatedOrbits[0].radius === 0) {
    for (const id of populatedOrbits[0].nodeIds) {
      nodeAngles.set(id, 0.0);
    }
  }

  const ORBIT_SPREAD_FACTOR = 0.65;

  // Hub-damped, inner-owner-prioritized barycentric angle + primary-owner contiguous block detection.
  // Private satellites (nodes whose only inner-ring neighbor is one service P, plus 1-hop intra-ring
  // satellites of P) stay anchored tightly to angle(P) as a contiguous fan so shared outer hubs
  // (e.g. Core libraries or shared DBs) never rip a service's libraries apart or interleave them.
  const hubDampedWeight = (neighborId: string, baseWeight: number, currentRadius: number): number => {
    const deg = Math.max(1, (graphAdj.get(neighborId) || []).length);
    const rN = nodeRadii.get(neighborId) ?? currentRadius;
    const dirBoost = rN < currentRadius ? 2.5 : rN > currentRadius ? 0.6 : 1.0;
    return (baseWeight * dirBoost) / Math.sqrt(deg);
  };

  const computeOwnerBlocks = (orbitNodeIds: string[], orbitRadius: number): {
    ownerByNode: Map<string, string>;
    multiBlockIdByNode: Map<string, string>;
  } => {
    const ringSet = new Set(orbitNodeIds);
    const ownerByNode = new Map<string, string>();
    const innerOwnersByNode = new Map<string, string[]>();

    let adjacentInnerRadius = 0;
    for (const id of orbitNodeIds) {
      const innerOwners: string[] = [];
      for (const { neighborId } of graphAdj.get(id) || []) {
        const rN = nodeRadii.get(neighborId) ?? 0;
        if (rN > 0 && rN < orbitRadius && nodeAngles.has(neighborId)) {
          innerOwners.push(neighborId);
          if (rN > adjacentInnerRadius) adjacentInnerRadius = rN;
        }
      }
      innerOwnersByNode.set(id, innerOwners);
      if (innerOwners.length === 1) {
        ownerByNode.set(id, innerOwners[0]);
      }
    }

    // Pass 2: 1-hop intra-ring propagation for indirect private satellites (e.g. Service -> Logic -> Data)
    for (const id of orbitNodeIds) {
      if (ownerByNode.has(id) || (innerOwnersByNode.get(id)?.length ?? 0) > 0) continue;
      const candidateOwners = new Set<string>();
      for (const { neighborId } of graphAdj.get(id) || []) {
        if (ringSet.has(neighborId)) {
          const own = ownerByNode.get(neighborId);
          if (own) candidateOwners.add(own);
        }
      }
      if (candidateOwners.size === 1) {
        ownerByNode.set(id, Array.from(candidateOwners)[0]);
      }
    }

    // Pass 3: Dominant inner-owner resolution for service-owned libraries also referenced by a gateway
    // or 1-2 peer consumers (e.g. Customer.GraphQL used by Customer + WebAppGateway, with intra-ring
    // edges to Customer.Contracts / Customer.Logic). Ubiquitous foundation libs (fan-in >= 4) stay free.
    for (const id of orbitNodeIds) {
      if (ownerByNode.has(id)) continue;
      const candidates = innerOwnersByNode.get(id) ?? [];
      if (candidates.length < 2 || candidates.length > 3) continue;

      const intraNbrs = (graphAdj.get(id) || [])
        .map((n) => n.neighborId)
        .filter((nid) => ringSet.has(nid));

      let bestOwner = '';
      let bestScore = -1;
      let secondScore = -1;

      for (const cand of candidates) {
        let score = 1 / Math.sqrt(Math.max(1, (graphAdj.get(cand) || []).length));
        const rC = nodeRadii.get(cand) ?? 0;
        if (adjacentInnerRadius > 0 && Math.abs(rC - adjacentInnerRadius) < 1e-3) {
          score += 1.0;
        }
        for (const nbr of intraNbrs) {
          if (ownerByNode.get(nbr) === cand) {
            score += 3.0;
          } else if (innerOwnersByNode.get(nbr)?.includes(cand)) {
            score += 1.5;
          }
        }
        if (score > bestScore) {
          secondScore = bestScore;
          bestScore = score;
          bestOwner = cand;
        } else if (score > secondScore) {
          secondScore = score;
        }
      }

      if (bestOwner && bestScore >= secondScore + 1.0) {
        ownerByNode.set(id, bestOwner);
      }
    }

    const membersByOwner = new Map<string, number>();
    for (const own of ownerByNode.values()) {
      membersByOwner.set(own, (membersByOwner.get(own) ?? 0) + 1);
    }
    const multiBlockIdByNode = new Map<string, string>();
    for (const [id, own] of ownerByNode.entries()) {
      if ((membersByOwner.get(own) ?? 0) >= 2) {
        multiBlockIdByNode.set(id, own);
      }
    }
    return { ownerByNode, multiBlockIdByNode };
  };

  const computeIdealAngleForOrbitNode = (
    id: string,
    orbitRadius: number,
    ownerByNode: Map<string, string>,
    multiBlockIdByNode: Map<string, string>,
    fallbackAngle?: number
  ): number | null => {
    const primaryOwner = multiBlockIdByNode.get(id);
    if (primaryOwner && nodeAngles.has(primaryOwner)) {
      const ownerAngle = nodeAngles.get(primaryOwner)!;
      // Nudge slightly (±0.025 rad) toward secondary non-owner pulls to minimize crossings inside the fan
      // without ever breaking contiguity around ownerAngle.
      const secondary = (graphAdj.get(id) || []).filter(
        (n) =>
          n.neighborId !== primaryOwner &&
          nodeAngles.has(n.neighborId) &&
          (nodeRadii.get(n.neighborId) ?? 0) > 0
      );
      if (secondary.length > 0) {
        const secAngle = circularMean(
          secondary.map((n) => ({
            angle: nodeAngles.get(n.neighborId)!,
            weight: hubDampedWeight(n.neighborId, n.weight, orbitRadius),
          }))
        );
        const delta = Math.atan2(Math.sin(secAngle - ownerAngle), Math.cos(secAngle - ownerAngle));
        const clampedNudge = Math.max(-0.025, Math.min(0.025, delta * 0.04));
        return normalizeAngle(ownerAngle + clampedNudge);
      }
      return ownerAngle;
    }

    const singleOwner = ownerByNode.get(id);
    if (singleOwner && nodeAngles.has(singleOwner)) {
      const ownerAngle = nodeAngles.get(singleOwner)!;
      const others = (graphAdj.get(id) || []).filter(
        (n) =>
          n.neighborId !== singleOwner &&
          nodeAngles.has(n.neighborId) &&
          (nodeRadii.get(n.neighborId) ?? 0) > 0
      );
      if (others.length === 0) return ownerAngle;
      return circularMean([
        { angle: ownerAngle, weight: hubDampedWeight(singleOwner, 3.0, orbitRadius) },
        ...others.map((n) => ({
          angle: nodeAngles.get(n.neighborId)!,
          weight: hubDampedWeight(n.neighborId, n.weight * 0.5, orbitRadius),
        })),
      ]);
    }

    const nbrs = (graphAdj.get(id) || []).filter(
      (n) => nodeAngles.has(n.neighborId) && (nodeRadii.get(n.neighborId) ?? 1) > 0
    );
    if (nbrs.length > 0) {
      return circularMean(
        nbrs.map((n) => ({
          angle: nodeAngles.get(n.neighborId)!,
          weight: hubDampedWeight(n.neighborId, n.weight, orbitRadius),
        }))
      );
    }
    return fallbackAngle ?? null;
  };

  // Outward sweep for subsequent rings
  if (firstNonZeroRingIdx !== -1) {
    for (let idx = firstNonZeroRingIdx + 1; idx < populatedOrbits.length; idx++) {
      const orbit = populatedOrbits[idx];
      const { ownerByNode, multiBlockIdByNode } = computeOwnerBlocks(orbit.nodeIds, orbit.radius);
      const connected: string[] = [];
      const disconnected: string[] = [];
      const ideal = new Map<string, number>();

      orbit.nodeIds.forEach((id) => {
        const ang = computeIdealAngleForOrbitNode(id, orbit.radius, ownerByNode, multiBlockIdByNode);
        if (ang !== null) {
          ideal.set(id, ang);
          connected.push(id);
        } else {
          disconnected.push(id);
        }
      });

      const badgeHalf = Math.max(Math.PI / 15, 70 / Math.max(1, orbit.radius));
      const available = 2 * Math.PI - 2 * badgeHalf;

      if (connected.length === 0) {
        const N = disconnected.length;
        const step = available / N;
        const startAngle = -Math.PI / 2 + badgeHalf + step / 2;
        disconnected.forEach((id, i) => {
          ideal.set(id, normalizeAngle(startAngle + i * step));
        });
      } else {
        const meanConnected = circularMean(
          connected.map((id) => ({ angle: ideal.get(id)!, weight: 1 }))
        );
        const opposite = normalizeAngle(meanConnected + Math.PI);
        const M = disconnected.length;
        const discStep = Math.min(Math.PI / 4, available / Math.max(1, M * 2));
        const discStart = normalizeAngle(opposite - ((M - 1) * discStep) / 2);
        disconnected.forEach((id, i) => {
          ideal.set(id, normalizeAngle(discStart + i * discStep));
        });
      }

      const relaxed = relaxOrbitWithBadgeExclusion(
        orbit.nodeIds,
        ideal,
        orbit.radius,
        minArcSpacing,
        ORBIT_SPREAD_FACTOR
      );
      const badgeMax = -Math.PI / 2 + badgeHalf;
      const toUnrolled = (ang: number): number => {
        let rel = (ang - badgeMax) % (2 * Math.PI);
        if (rel < 0) rel += 2 * Math.PI;
        return rel;
      };
      const sortedIds = [...orbit.nodeIds].sort(
        (a, b) => toUnrolled(relaxed.get(a) ?? 0) - toUnrolled(relaxed.get(b) ?? 0)
      );
      const slotAngles = sortedIds.map((id) => relaxed.get(id) ?? 0);
      optimizeSlotAssignment(sortedIds, slotAngles, orbit.radius, nodeAngles, nodeRadii, graphAdj, true, multiBlockIdByNode);
    }

    // Multi-pass iterative barycentric + 2-opt relaxation to globally minimize chord lengths
    for (let pass = 0; pass < 3; pass++) {
      // Inward sweep (preserve innermost non-zero ring as a full-circle anchor so orbits don't collapse to one side)
      for (let idx = populatedOrbits.length - 2; idx > firstNonZeroRingIdx; idx--) {
        const orbit = populatedOrbits[idx];
        const { ownerByNode, multiBlockIdByNode } = computeOwnerBlocks(orbit.nodeIds, orbit.radius);
        const ideal = new Map<string, number>();
        orbit.nodeIds.forEach((id) => {
          const ang = computeIdealAngleForOrbitNode(
            id,
            orbit.radius,
            ownerByNode,
            multiBlockIdByNode,
            nodeAngles.get(id) ?? 0.0
          );
          ideal.set(id, ang ?? nodeAngles.get(id) ?? 0.0);
        });
        const relaxed = relaxOrbitWithBadgeExclusion(
          orbit.nodeIds,
          ideal,
          orbit.radius,
          minArcSpacing,
          ORBIT_SPREAD_FACTOR
        );
        const badgeHalf = Math.max(Math.PI / 15, 70 / Math.max(1, orbit.radius));
        const badgeMax = -Math.PI / 2 + badgeHalf;
        const toUnrolled = (ang: number): number => {
          let rel = (ang - badgeMax) % (2 * Math.PI);
          if (rel < 0) rel += 2 * Math.PI;
          return rel;
        };
        const sortedIds = [...orbit.nodeIds].sort(
          (a, b) => toUnrolled(relaxed.get(a) ?? 0) - toUnrolled(relaxed.get(b) ?? 0)
        );
        const slotAngles = sortedIds.map((id) => relaxed.get(id) ?? 0);
        optimizeSlotAssignment(sortedIds, slotAngles, orbit.radius, nodeAngles, nodeRadii, graphAdj, true, multiBlockIdByNode);
      }

      // Outward sweep
      for (let idx = firstNonZeroRingIdx + 1; idx < populatedOrbits.length; idx++) {
        const orbit = populatedOrbits[idx];
        const { ownerByNode, multiBlockIdByNode } = computeOwnerBlocks(orbit.nodeIds, orbit.radius);
        const ideal = new Map<string, number>();
        orbit.nodeIds.forEach((id) => {
          const ang = computeIdealAngleForOrbitNode(
            id,
            orbit.radius,
            ownerByNode,
            multiBlockIdByNode,
            nodeAngles.get(id) ?? 0.0
          );
          ideal.set(id, ang ?? nodeAngles.get(id) ?? 0.0);
        });
        const relaxed = relaxOrbitWithBadgeExclusion(
          orbit.nodeIds,
          ideal,
          orbit.radius,
          minArcSpacing,
          ORBIT_SPREAD_FACTOR
        );
        const badgeHalf = Math.max(Math.PI / 15, 70 / Math.max(1, orbit.radius));
        const badgeMax = -Math.PI / 2 + badgeHalf;
        const toUnrolled = (ang: number): number => {
          let rel = (ang - badgeMax) % (2 * Math.PI);
          if (rel < 0) rel += 2 * Math.PI;
          return rel;
        };
        const sortedIds = [...orbit.nodeIds].sort(
          (a, b) => toUnrolled(relaxed.get(a) ?? 0) - toUnrolled(relaxed.get(b) ?? 0)
        );
        const slotAngles = sortedIds.map((id) => relaxed.get(id) ?? 0);
        optimizeSlotAssignment(sortedIds, slotAngles, orbit.radius, nodeAngles, nodeRadii, graphAdj, true, multiBlockIdByNode);
      }
    }
    // Sparse-orbit collinearity & transit-edge staggering pass:
    // When consecutive single-node orbits share the same radial ray (e.g. all at 6 o'clock),
    // edges spanning >= 2 orbits stack directly on top of intermediate nodes and other edges.
    // Deflect sparse-ring nodes slightly along their orbit arc to separate transit edges cleanly.
    const pointToSegmentDist = (
      px: number,
      py: number,
      ax: number,
      ay: number,
      bx: number,
      by: number
    ): number => {
      const dx = bx - ax;
      const dy = by - ay;
      const lenSq = dx * dx + dy * dy;
      if (lenSq < 1e-6) return Math.hypot(px - ax, py - ay);
      const t = Math.max(0, Math.min(1, ((px - ax) * dx + (py - ay) * dy) / lenSq));
      return Math.hypot(px - (ax + t * dx), py - (ay + t * dy));
    };

    const getPos = (id: string): { x: number; y: number } => {
      const r = nodeRadii.get(id) ?? 0;
      if (r === 0) return { x: 0, y: 0 };
      const a = nodeAngles.get(id) ?? 0;
      return { x: r * Math.cos(a), y: r * Math.sin(a) };
    };

    const singleNodeRingIndices = populatedOrbits
      .map((o, i) => (o.radius > 0 && o.nodeIds.length === 1 ? i : -1))
      .filter((i) => i >= 0);

    if (singleNodeRingIndices.length >= 2) {
      for (let sIdx = 1; sIdx < singleNodeRingIndices.length; sIdx++) {
        const ringIdx = singleNodeRingIndices[sIdx];
        const orbit = populatedOrbits[ringIdx];
        const nodeId = orbit.nodeIds[0];
        const baseAngle = nodeAngles.get(nodeId) ?? Math.PI / 2;
        const R = orbit.radius;
        const badgeHalf = Math.max(Math.PI / 15, 70 / Math.max(1, R));
        const badgeMin = -Math.PI / 2 - badgeHalf;
        const badgeMax = -Math.PI / 2 + badgeHalf;

        // Alternate preferred side per sparse ring so staggered nodes form a balanced fan
        const prefSign = sIdx % 2 === 1 ? -1 : 1;
        const rawOffsets = [0, 0.28, -0.28, 0.44, -0.44, 0.6, -0.6];
        const candidates = rawOffsets.map((o) => normalizeAngle(baseAngle + o * prefSign));

        let bestAngle = baseAngle;
        let bestCost = Infinity;

        for (let c = 0; c < candidates.length; c++) {
          const cand = candidates[c];
          if (cand >= badgeMin && cand <= badgeMax) continue;
          const cx = R * Math.cos(cand);
          const cy = R * Math.sin(cand);
          let cost = 0;

          // 1. Penalize any unrelated edge segment passing right through this node
          for (const e of visibleEdges) {
            if (e.source === nodeId || e.target === nodeId) continue;
            const p1 = getPos(e.source);
            const p2 = getPos(e.target);
            const d = pointToSegmentDist(cx, cy, p1.x, p1.y, p2.x, p2.y);
            if (d < 56) {
              cost += 120 + (56 - d);
            }
          }

          // 2. Penalize edges incident to this node passing right through other single-node rings
          for (const e of visibleEdges) {
            if (e.source !== nodeId && e.target !== nodeId) continue;
            const peerId = e.source === nodeId ? e.target : e.source;
            const peerPos = getPos(peerId);
            for (const otherRingIdx of singleNodeRingIndices) {
              if (otherRingIdx === ringIdx) continue;
              const otherId = populatedOrbits[otherRingIdx].nodeIds[0];
              if (otherId === peerId) continue;
              const otherPos = getPos(otherId);
              const d = pointToSegmentDist(otherPos.x, otherPos.y, cx, cy, peerPos.x, peerPos.y);
              if (d < 56) {
                cost += 100 + (56 - d);
              }
            }
          }

          // 3. Mildly penalize exact radial collinearity with earlier single-node rings
          for (let prev = 0; prev < sIdx; prev++) {
            const prevId = populatedOrbits[singleNodeRingIndices[prev]].nodeIds[0];
            const prevAng = nodeAngles.get(prevId) ?? Math.PI / 2;
            const angDiff = Math.abs(normalizeAngle(cand - prevAng));
            if (angDiff < 0.16) {
              cost += 20 * (1 - angDiff / 0.16);
            }
          }

          // 4. Prefer smaller deflection when collision costs tie
          const delta = Math.abs(normalizeAngle(cand - baseAngle));
          cost += delta * delta * 8;

          if (cost < bestCost) {
            bestCost = cost;
            bestAngle = cand;
          }
        }

        nodeAngles.set(nodeId, bestAngle);
      }
    }
  }

  const positions = new Map<string, { x: number; y: number }>();

  for (const orbit of populatedOrbits) {
    const R = orbit.radius;
    for (const id of orbit.nodeIds) {
      nodeRadii.set(id, R);
      if (R === 0) {
        positions.set(id, { x: 0, y: 0 });
      } else {
        const theta = nodeAngles.get(id) ?? 0;
        positions.set(id, {
          x: Math.round(R * Math.cos(theta)),
          y: Math.round(R * Math.sin(theta)),
        });
      }
    }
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

  return {
    positions,
    nodeAngles,
    nodeRadii,
    guides,
    populatedOrbits,
  };
}

export interface ConcentricViewportFit {
  zoom: number;
  pan: { x: number; y: number };
}

/**
 * Computes the exact Cytoscape `{ zoom, pan }` that centers the concentric orbit origin `(0, 0)`
 * in the viewport and fits every orbit ring (plus outer node radii, labels, and the 12 o'clock
 * orbit pill badge) inside the viewport instead of centering on the node center-of-mass.
 */
export function computeConcentricOrbitFit(
  guides: ReadonlyArray<{ radius: number }>,
  viewport: { width: number; height: number },
  options?: {
    padding?: number;
    nodeMargin?: number;
    extraHalfExtent?: number;
    minZoom?: number;
    maxZoom?: number;
  }
): ConcentricViewportFit | null {
  const w = viewport.width;
  const h = viewport.height;
  if (!Number.isFinite(w) || !Number.isFinite(h) || w <= 0 || h <= 0) {
    return null;
  }

  let maxRadius = 0;
  for (const g of guides) {
    if (Number.isFinite(g.radius) && g.radius > maxRadius) {
      maxRadius = g.radius;
    }
  }

  const padding = options?.padding ?? 48;
  const nodeMargin = options?.nodeMargin ?? 92;
  const halfExtent = Math.max(maxRadius + nodeMargin, options?.extraHalfExtent ?? 0, 140);

  const availW = Math.max(80, w - 2 * padding);
  const availH = Math.max(80, h - 2 * padding);
  const rawZoom = Math.min(availW, availH) / (2 * halfExtent);
  const minZoom = options?.minZoom ?? 0.08;
  const maxZoom = options?.maxZoom ?? 1.4;
  const zoom = Math.max(minZoom, Math.min(maxZoom, rawZoom));

  return {
    zoom,
    pan: { x: w / 2, y: h / 2 },
  };
}

/**
 * Deterministic 2-opt circular ordering for the innermost non-zero orbit (typically Orbit 0).
 * Places strongly connected nodes adjacent around the circle and directly penalizes chord
 * crossings, cutting central chord intersections by 50-70% in <1ms (skipped when N <= 3 or N > 40).
 */
export function optimizeOrbit0Order(
  orbitNodeIds: ReadonlyArray<string>,
  edges: ReadonlyArray<ConcentricEdgeInput>
): string[] {
  const n = orbitNodeIds.length;
  if (n <= 3 || n > 40) return [...orbitNodeIds];

  const idSet = new Set(orbitNodeIds);
  const internalEdges: Array<{ s: string; t: string; w: number }> = [];
  for (const e of edges) {
    if (e.source !== e.target && idSet.has(e.source) && idSet.has(e.target)) {
      internalEdges.push({ s: e.source, t: e.target, w: Math.max(1, e.count ?? 1) });
    }
  }
  if (internalEdges.length === 0) return [...orbitNodeIds];

  const order = [...orbitNodeIds];
  const score = (arr: string[]): number => {
    const pos = new Map<string, number>();
    for (let i = 0; i < arr.length; i++) pos.set(arr[i], i);
    let cost = 0;
    for (const e of internalEdges) {
      const i = pos.get(e.s)!;
      const j = pos.get(e.t)!;
      const d = Math.min(Math.abs(i - j), n - Math.abs(i - j));
      cost += e.w * d * d;
    }
    for (let a = 0; a < internalEdges.length; a++) {
      let u1 = pos.get(internalEdges[a].s)!;
      let v1 = pos.get(internalEdges[a].t)!;
      if (u1 > v1) [u1, v1] = [v1, u1];
      for (let b = a + 1; b < internalEdges.length; b++) {
        let u2 = pos.get(internalEdges[b].s)!;
        let v2 = pos.get(internalEdges[b].t)!;
        if (u2 > v2) [u2, v2] = [v2, u2];
        if (u1 === u2 || u1 === v2 || v1 === u2 || v1 === v2) continue;
        const crosses =
          (u1 < u2 && u2 < v1 && v1 < v2) || (u2 < u1 && u1 < v2 && v2 < v1);
        if (crosses) {
          cost += 28 * Math.sqrt(internalEdges[a].w * internalEdges[b].w);
        }
      }
    }
    return cost;
  };

  let bestScore = score(order);
  let improved = true;
  let guard = 0;
  while (improved && guard++ < 40) {
    improved = false;
    for (let i = 0; i < n - 1; i++) {
      for (let j = i + 1; j < n; j++) {
        [order[i], order[j]] = [order[j], order[i]];
        const s = score(order);
        if (s + 1e-6 < bestScore) {
          bestScore = s;
          improved = true;
        } else {
          [order[i], order[j]] = [order[j], order[i]];
        }
      }
    }
  }
  return order;
}
