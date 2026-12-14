/**
 * swimlanesLayout.ts
 *
 * Implements a structured horizontal Architectural Swimlane / Pipeline layout for DomainArchitectureView.
 * Columns/Lanes:
 *   Lane 0: 🚀 Clients & Ingress (Frontends, API Gateways, Public Endpoints)
 *   Lane 1: ⚙️ Primary Services (Gateway-facing Tier 1 Microservices)
 *   Lane 2: 🏛️ Domain Services (Internal Business Domain Microservices)
 *   Lane 3: ⚡ Background Workers (Schedulers, Ad Hubs, Async Workers)
 *   Lane 4: ✉️ Event Bus & Topics (RabbitMQ Exchanges, PubSub Topics)
 *   Lane 5: 🗄️ Databases & Storage (PostgreSQL, ClickHouse, Redis, External APIs)
 *
 * Nodes in each lane are ordered barycentrically (pulled towards connected nodes in adjacent lanes)
 * to strictly minimize edge crossings.
 */

export interface SwimlaneNodeInput {
  id: string;
  echelonTier: number; // 0..5
  kind: string; // 'Ingress' | 'Service' | 'Worker' | 'Topic' | 'Database' | etc.
  name: string;
  displayName?: string;
}

export interface SwimlaneEdgeInput {
  source: string;
  target: string;
  count?: number;
}

export interface SwimlaneGuide {
  id: string;
  title: string;
  icon: string;
  count: number;
  x: number;
  y: number;
  width: number;
  height: number;
  color: string;
}

export interface SwimlanePopulatedLane {
  levelIndex: number;
  title: string;
  icon: string;
  nodeIds: string[];
}

export interface SwimlanesLayoutResult {
  positions: Map<string, { x: number; y: number }>;
  lanes: SwimlaneGuide[];
  populatedLanes: SwimlanePopulatedLane[];
  bounds: { minX: number; maxX: number; minY: number; maxY: number };
}

export interface TierDefinition {
  tier: number;
  title: string;
  icon?: string;
  color?: string;
  accentBg?: string;
}

export type LaneDefinition = TierDefinition;

const LANE_DEFINITIONS: LaneDefinition[] = [
  { tier: 0, title: 'Clients & Ingress', icon: '', color: '#5b9bd5', accentBg: 'rgba(91, 155, 213, 0.06)' },
  { tier: 1, title: 'Primary Services', icon: '', color: '#5b9e84', accentBg: 'rgba(91, 158, 132, 0.06)' },
  { tier: 2, title: 'Domain Services', icon: '', color: '#7480b8', accentBg: 'rgba(116, 128, 184, 0.06)' },
  { tier: 3, title: 'Workers & Async', icon: '', color: '#9c7eb8', accentBg: 'rgba(156, 126, 184, 0.06)' },
  { tier: 4, title: 'Event Bus & Topics', icon: '', color: '#b8944f', accentBg: 'rgba(184, 148, 79, 0.06)' },
  { tier: 5, title: 'Databases & Storage', icon: '', color: '#927ab3', accentBg: 'rgba(146, 122, 179, 0.06)' },
];

export const SWIMLANE_TITLES: Record<number, string> = {
  0: 'Clients & Ingress',
  1: 'Primary Services',
  2: 'Domain Services',
  3: 'Workers & Async',
  4: 'Event Bus & Topics',
  5: 'Databases & Storage',
  6: 'Foundation & Storage',
  7: 'External Services',
  8: 'Outer Layer',
  9: 'Outer Layer',
};

function inferDynamicLaneDefinition(tier: number, laneNodes: SwimlaneNodeInput[]): LaneDefinition {
  const kinds = laneNodes.map((n) => (n.kind || '').toLowerCase());
  const allExternal = kinds.length > 0 && kinds.every((k) => k.includes('external') || k === 'cloud');
  const allTable = kinds.length > 0 && kinds.every((k) => k === 'table' || k === 'procedure' || k === 'dbschema' || k === 'dataset');
  const allDb = kinds.length > 0 && kinds.every((k) => k === 'database' || k === 'cache' || k === 'storage');
  const allTopic = kinds.length > 0 && kinds.every((k) => k === 'topic' || k === 'queue' || k === 'broker');
  const allLib = kinds.length > 0 && kinds.every((k) => k === 'library' || k === 'package');

  if (allExternal) {
    return { tier, title: 'External Services', icon: '', color: '#548c8d', accentBg: 'rgba(84, 140, 141, 0.06)' };
  }
  if (allTable) {
    return { tier, title: 'Tables & Schemas', icon: '', color: '#a78bfa', accentBg: 'rgba(167, 139, 250, 0.06)' };
  }
  if (allDb) {
    return { tier, title: 'Databases & Storage', icon: '', color: '#927ab3', accentBg: 'rgba(146, 122, 179, 0.06)' };
  }
  if (allTopic) {
    return { tier, title: 'Event Bus & Topics', icon: '', color: '#b8944f', accentBg: 'rgba(184, 148, 79, 0.06)' };
  }
  if (allLib) {
    return { tier, title: 'Shared Libraries', icon: '', color: '#51987e', accentBg: 'rgba(81, 152, 126, 0.06)' };
  }
  return {
    tier,
    title: SWIMLANE_TITLES[tier] ?? `Layer ${tier}`,
    icon: '',
    color: '#7480b8',
    accentBg: 'rgba(116, 128, 184, 0.06)',
  };
}

export function computeSwimlanesLayout(
  nodes: SwimlaneNodeInput[],
  edges: SwimlaneEdgeInput[],
  air: number = 1.2,
  tierDefinitions?: TierDefinition[],
  laneOrder?: number[],
  baseIconSize?: number
): SwimlanesLayoutResult {
  const positions = new Map<string, { x: number; y: number }>();
  if (nodes.length === 0) {
    return {
      positions,
      lanes: [],
      populatedLanes: [],
      bounds: { minX: 0, maxX: 0, minY: 0, maxY: 0 },
    };
  }

  // 1. Group nodes into dynamic topological lanes (supports 0..9+ without clamping >5 to lane 2)
  const isCustomDefs = Array.isArray(tierDefinitions);
  const laneDefs: LaneDefinition[] = isCustomDefs ? [...tierDefinitions] : [...LANE_DEFINITIONS];
  const nodeById = new Map<string, SwimlaneNodeInput>();
  for (const n of nodes) nodeById.set(n.id, n);

  const laneBuckets = new Map<number, string[]>();
  for (const def of laneDefs) laneBuckets.set(def.tier, []);

  const fallbackTier = laneDefs.length > 0 ? laneDefs[Math.min(2, laneDefs.length - 1)].tier : 0;

  for (const n of nodes) {
    let t = Number.isFinite(n.echelonTier) ? Math.max(0, Math.round(n.echelonTier)) : fallbackTier;
    if (isCustomDefs) {
      if (!laneBuckets.has(t)) t = fallbackTier;
    } else if (!laneBuckets.has(t)) {
      laneBuckets.set(t, []);
    }
    const bucket = laneBuckets.get(t);
    if (bucket) bucket.push(n.id);
    else (laneBuckets.get(fallbackTier) || []).push(n.id);
  }

  if (!isCustomDefs) {
    const existingTiers = new Set(laneDefs.map((d) => d.tier));
    const extraTiers = Array.from(laneBuckets.keys())
      .filter((t) => !existingTiers.has(t) && (laneBuckets.get(t)?.length || 0) > 0)
      .sort((a, b) => a - b);
    for (const t of extraTiers) {
      const bucketNodes = (laneBuckets.get(t) || [])
        .map((id) => nodeById.get(id))
        .filter((x): x is SwimlaneNodeInput => Boolean(x));
      laneDefs.push(inferDynamicLaneDefinition(t, bucketNodes));
    }
  }

  // 2. Identify populated lanes (in configured or natural tier order, appending any dynamic tiers > 5)
  const populatedLanes: Array<{ def: LaneDefinition; nodeIds: string[] }> = [];
  const baseOrder = laneOrder ? [...laneOrder] : laneDefs.map((d) => d.tier);
  for (const d of laneDefs) {
    if (!baseOrder.includes(d.tier)) baseOrder.push(d.tier);
  }
  for (const tier of baseOrder) {
    const def = laneDefs.find((d) => d.tier === tier);
    if (!def) continue;
    const list = laneBuckets.get(def.tier) || [];
    if (list.length > 0 && !populatedLanes.some((p) => p.def.tier === def.tier)) {
      populatedLanes.push({ def, nodeIds: list });
    }
  }

  if (populatedLanes.length === 0) {
    return {
      positions,
      lanes: [],
      populatedLanes: [],
      bounds: { minX: 0, maxX: 0, minY: 0, maxY: 0 },
    };
  }

  // 3. Build undirected weighted adjacency + lane index lookup for crossing minimization
  const laneIndexByNode = new Map<string, number>();
  populatedLanes.forEach((lane, lIdx) => {
    for (const id of lane.nodeIds) laneIndexByNode.set(id, lIdx);
  });

  const adj = new Map<string, Array<{ id: string; weight: number }>>();
  for (const n of nodes) adj.set(n.id, []);
  for (const e of edges) {
    if (e.source === e.target) continue;
    const w = e.count || 1;
    adj.get(e.source)?.push({ id: e.target, weight: w });
    adj.get(e.target)?.push({ id: e.source, weight: w });
  }

  // 4. Dimensions & Adaptive Sub-Columns (prevents tall single-column sausages on dense tiers)
  const effBaseIcon = baseIconSize ?? 52;
  const subColWidth = Math.max(Math.round(230 * air), Math.round(effBaseIcon * 4.2 * air));
  const lanePadX = Math.round(36 * air);
  const laneSpacing = Math.round(92 * air);
  const nodeHeight = Math.round(effBaseIcon * 1.15 * air);
  const nodeGap = Math.round(Math.max(36, effBaseIcon * 0.85) * air);
  const maxRowsPerSubCol = 10;

  const laneMeta = populatedLanes.map((lane) => {
    const subCols = lane.nodeIds.length > maxRowsPerSubCol
      ? Math.min(3, Math.ceil(lane.nodeIds.length / maxRowsPerSubCol))
      : 1;
    const width = subCols === 1
      ? Math.max(Math.round(280 * air), Math.round(effBaseIcon * 4.8 * air))
      : subCols * subColWidth + lanePadX * 2;
    return { subCols, width };
  });

  // Compute variable lane center X coordinates (centered horizontally around 0)
  const totalWidth =
    laneMeta.reduce((acc, m) => acc + m.width, 0) +
    Math.max(0, populatedLanes.length - 1) * laneSpacing;
  const laneXCoords: number[] = [];
  let cursorX = -totalWidth / 2;
  for (let i = 0; i < populatedLanes.length; i++) {
    const w = laneMeta[i].width;
    laneXCoords.push(Math.round(cursorX + w / 2));
    cursorX += w + laneSpacing;
  }

  // 5. Initial vertical ordering: sort by degree desc then name asc
  const nodeYMap = new Map<string, number>();
  const assignLaneY = (laneIdx: number) => {
    const lane = populatedLanes[laneIdx];
    const subCols = laneMeta[laneIdx].subCols;
    const rows = Math.ceil(lane.nodeIds.length / subCols);
    const laneTotalH = rows * nodeHeight + Math.max(0, rows - 1) * nodeGap;
    const topY = -laneTotalH / 2 + nodeHeight / 2;
    lane.nodeIds.forEach((id, i) => {
      const row = subCols === 1 ? i : Math.floor(i / subCols);
      nodeYMap.set(id, Math.round(topY + row * (nodeHeight + nodeGap)));
    });
  };

  populatedLanes.forEach((lane, lIdx) => {
    lane.nodeIds.sort((a, b) => {
      const degA = adj.get(a)?.length || 0;
      const degB = adj.get(b)?.length || 0;
      if (degB !== degA) return degB - degA;
      const nameA = (nodeById.get(a)?.name || a).toLowerCase();
      const nameB = (nodeById.get(b)?.name || b).toLowerCase();
      return nameA.localeCompare(nameB);
    });
    assignLaneY(lIdx);
  });

  // 6. Bidirectional barycentric relaxation passes (6 sweeps to minimize edge crossings)
  const relaxLane = (lIdx: number, neighborDir: 'left' | 'right') => {
    const lane = populatedLanes[lIdx];
    const ideals = new Map<string, number>();
    for (const id of lane.nodeIds) {
      const neighbors = adj.get(id) || [];
      let sumY = 0;
      let sumW = 0;
      for (const nb of neighbors) {
        const nbLane = laneIndexByNode.get(nb.id);
        if (nbLane === undefined) continue;
        const match = neighborDir === 'left' ? nbLane < lIdx : nbLane > lIdx;
        if (!match) continue;
        const ny = nodeYMap.get(nb.id);
        if (ny !== undefined) {
          // Prefer closer lanes slightly more to keep local edges straight
          const distFactor = 1 / Math.max(1, Math.abs(nbLane - lIdx));
          const w = nb.weight * distFactor;
          sumY += ny * w;
          sumW += w;
        }
      }
      ideals.set(id, sumW > 0 ? sumY / sumW : (nodeYMap.get(id) ?? 0));
    }

    lane.nodeIds.sort((a, b) => (ideals.get(a) ?? 0) - (ideals.get(b) ?? 0));
    assignLaneY(lIdx);
  };

  for (let pass = 0; pass < 6; pass++) {
    for (let l = 1; l < populatedLanes.length; l++) {
      relaxLane(l, 'left');
    }
    for (let l = populatedLanes.length - 2; l >= 0; l--) {
      relaxLane(l, 'right');
    }
  }

  // 7. Assign final (x, y) positions including multi-column offset inside dense lanes
  let globalMinX = Infinity;
  let globalMaxX = -Infinity;
  let globalMinY = Infinity;
  let globalMaxY = -Infinity;

  populatedLanes.forEach((lane, lIdx) => {
    const cx = laneXCoords[lIdx];
    const subCols = laneMeta[lIdx].subCols;
    const rows = Math.ceil(lane.nodeIds.length / subCols);
    const laneTotalH = rows * nodeHeight + Math.max(0, rows - 1) * nodeGap;
    const topY = -laneTotalH / 2 + nodeHeight / 2;

    lane.nodeIds.forEach((id, i) => {
      const row = subCols === 1 ? i : Math.floor(i / subCols);
      const col = subCols === 1 ? 0 : i % subCols;
      const rowCount =
        subCols === 1
          ? 1
          : Math.min(subCols, lane.nodeIds.length - row * subCols);
      const xOffset = (col - (rowCount - 1) / 2) * subColWidth;
      const x = Math.round(cx + xOffset);
      const y = Math.round(topY + row * (nodeHeight + nodeGap));
      positions.set(id, { x, y });
      if (x < globalMinX) globalMinX = x;
      if (x > globalMaxX) globalMaxX = x;
      if (y < globalMinY) globalMinY = y;
      if (y > globalMaxY) globalMaxY = y;
    });
  });

  // 8. Generate SVG Lane Guides / Backdrops with proper top header reserve
  const headerReserve = Math.round(92 * air);
  const bottomPad = Math.round(72 * air);
  const contentSpanY = Math.max(globalMaxY - globalMinY, 360 * air);
  const laneBoxY = Math.round(globalMinY - headerReserve);
  const maxLaneSpanY = Math.round(contentSpanY + headerReserve + bottomPad);

  const guides: SwimlaneGuide[] = populatedLanes.map((lane, lIdx) => {
    const cx = laneXCoords[lIdx];
    const w = laneMeta[lIdx].width;
    const h = maxLaneSpanY;
    return {
      id: `swimlane:${lane.def.tier}`,
      title: lane.def.title,
      icon: lane.def.icon ?? '',
      count: lane.nodeIds.length,
      x: Math.round(cx - w / 2),
      y: laneBoxY,
      width: Math.round(w),
      height: Math.round(h),
      color: lane.def.color ?? '#7480b8',
    };
  });

  return {
    positions,
    lanes: guides,
    populatedLanes: populatedLanes.map((l) => ({
      levelIndex: l.def.tier,
      title: l.def.title,
      icon: l.def.icon ?? '🏛️',
      nodeIds: l.nodeIds,
    })),
    bounds: {
      minX: globalMinX,
      maxX: globalMaxX,
      minY: globalMinY,
      maxY: globalMaxY,
    },
  };
}
