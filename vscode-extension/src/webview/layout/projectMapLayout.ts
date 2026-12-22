/**
 * Project Map concentric layout.
 *
 * Rings are the backend-provided tiers (0 = center). Within each ring nodes are equispaced and ordered by the
 * circular mean angle of their already-placed neighbours (barycentric ordering), which keeps connected modules
 * on the same side of the map and reduces edge crossings.
 */

export interface ProjectMapLayoutNode {
  id: string;
  tier: number;
  /** Visual radius in px; used to size rings so nodes never overlap. */
  radius: number;
}

export interface ProjectMapLayoutEdge {
  source: string;
  target: string;
}

export interface ProjectMapRing {
  tier: number;
  radius: number;
  nodeIds: string[];
}

export interface ProjectMapLayoutResult {
  positions: Record<string, { x: number; y: number; angle: number }>;
  rings: ProjectMapRing[];
  /** Half-width of the square that contains the whole layout (including label margin). */
  extent: number;
}

export interface ProjectMapLayoutOptions {
  ringGap?: number;
  labelSpace?: number;
  firstRingMinRadius?: number;
  margin?: number;
}

const TWO_PI = Math.PI * 2;
const START_ANGLE = -Math.PI / 2;

export function normalizeAngle(a: number): number {
  let x = a % TWO_PI;
  if (x < 0) x += TWO_PI;
  return x;
}

export function circularMean(angles: number[]): number | null {
  if (angles.length === 0) return null;
  let sx = 0;
  let sy = 0;
  for (const a of angles) {
    sx += Math.cos(a);
    sy += Math.sin(a);
  }
  if (Math.abs(sx) < 1e-9 && Math.abs(sy) < 1e-9) return null;
  return Math.atan2(sy, sx);
}

export function computeProjectMapLayout(
  nodes: ProjectMapLayoutNode[],
  edges: ProjectMapLayoutEdge[],
  options: ProjectMapLayoutOptions = {}
): ProjectMapLayoutResult {
  const ringGap = options.ringGap ?? 140;
  const labelSpace = options.labelSpace ?? 70;
  const firstRingMinRadius = options.firstRingMinRadius ?? 110;
  const margin = options.margin ?? 90;

  const byTier = new Map<number, ProjectMapLayoutNode[]>();
  for (const n of nodes) {
    const list = byTier.get(n.tier) ?? [];
    list.push(n);
    byTier.set(n.tier, list);
  }
  const tiers = [...byTier.keys()].sort((a, b) => a - b);

  const neighbors = new Map<string, Set<string>>();
  for (const e of edges) {
    if (e.source === e.target) continue;
    if (!neighbors.has(e.source)) neighbors.set(e.source, new Set());
    if (!neighbors.has(e.target)) neighbors.set(e.target, new Set());
    neighbors.get(e.source)!.add(e.target);
    neighbors.get(e.target)!.add(e.source);
  }

  const positions: ProjectMapLayoutResult['positions'] = {};
  const rings: ProjectMapRing[] = [];
  let prevRadius = 0;

  tiers.forEach((tier, ringIndex) => {
    const ringNodes = [...(byTier.get(tier) ?? [])].sort((a, b) => a.id.localeCompare(b.id));
    const maxNodeRadius = Math.max(...ringNodes.map((n) => n.radius), 10);
    const spacing = maxNodeRadius * 2 + labelSpace;
    const needed = (ringNodes.length * spacing) / TWO_PI;

    let radius: number;
    if (ringIndex === 0 && ringNodes.length === 1) {
      radius = 0;
    } else if (ringIndex === 0) {
      radius = Math.max(firstRingMinRadius, needed);
    } else {
      radius = Math.max(prevRadius + ringGap, needed, firstRingMinRadius);
    }

    const ordered = orderRing(ringNodes, neighbors, positions);
    const step = ordered.length > 0 ? TWO_PI / ordered.length : 0;
    const offset = ringOffset(ordered, neighbors, positions, step);

    ordered.forEach((n, k) => {
      const angle = radius === 0 ? 0 : offset + k * step;
      positions[n.id] = { x: Math.cos(angle) * radius, y: Math.sin(angle) * radius, angle };
    });

    rings.push({ tier, radius, nodeIds: ordered.map((n) => n.id) });
    prevRadius = radius;
  });

  return { positions, rings, extent: prevRadius + margin };
}

function weightedCircularMean(entries: Array<{ angle: number; weight: number }>): number | null {
  if (entries.length === 0) return null;
  let sinSum = 0;
  let cosSum = 0;
  for (const { angle, weight } of entries) {
    sinSum += Math.sin(angle) * weight;
    cosSum += Math.cos(angle) * weight;
  }
  if (Math.hypot(sinSum, cosSum) < 1e-9) return entries[0].angle;
  return Math.atan2(sinSum, cosSum);
}

function desiredAngle(
  id: string,
  neighbors: Map<string, Set<string>>,
  positions: ProjectMapLayoutResult['positions']
): number | null {
  const placed: Array<{ angle: number; weight: number }> = [];
  for (const nid of neighbors.get(id) ?? []) {
    const p = positions[nid];
    if (p && (p.x !== 0 || p.y !== 0)) {
      const deg = Math.max(1, neighbors.get(nid)?.size ?? 1);
      placed.push({ angle: Math.atan2(p.y, p.x), weight: 1 / Math.sqrt(deg) });
    }
  }
  return weightedCircularMean(placed);
}

function orderRing(
  ringNodes: ProjectMapLayoutNode[],
  neighbors: Map<string, Set<string>>,
  positions: ProjectMapLayoutResult['positions']
): ProjectMapLayoutNode[] {
  const ringSet = new Set(ringNodes.map((n) => n.id));
  const ownerByNode = new Map<string, string>();
  const innerOwnersByNode = new Map<string, string[]>();
  let maxInnerRadius = 0;

  for (const n of ringNodes) {
    const placedInner: string[] = [];
    for (const nid of neighbors.get(n.id) ?? []) {
      const p = positions[nid];
      if (p && (p.x !== 0 || p.y !== 0)) {
        placedInner.push(nid);
        const rP = Math.hypot(p.x, p.y);
        if (rP > maxInnerRadius) maxInnerRadius = rP;
      }
    }
    innerOwnersByNode.set(n.id, placedInner);
    if (placedInner.length === 1) {
      ownerByNode.set(n.id, placedInner[0]);
    }
  }

  // Pass 2: 1-hop intra-ring owner propagation for sibling chains (e.g. Service -> Logic -> Data)
  for (const n of ringNodes) {
    if (ownerByNode.has(n.id) || (innerOwnersByNode.get(n.id)?.length ?? 0) > 0) continue;
    const owners = new Set<string>();
    for (const nid of neighbors.get(n.id) ?? []) {
      if (ringSet.has(nid)) {
        const own = ownerByNode.get(nid);
        if (own) owners.add(own);
      }
    }
    if (owners.size === 1) {
      ownerByNode.set(n.id, Array.from(owners)[0]);
    }
  }

  // Pass 3: Dominant inner-owner resolution when a service-owned library is also referenced by a gateway
  for (const n of ringNodes) {
    if (ownerByNode.has(n.id)) continue;
    const candidates = innerOwnersByNode.get(n.id) ?? [];
    if (candidates.length < 2 || candidates.length > 3) continue;
    const intraNbrs = [...(neighbors.get(n.id) ?? [])].filter((nid) => ringSet.has(nid));

    let bestOwner = '';
    let bestScore = -1;
    let secondScore = -1;
    for (const cand of candidates) {
      let score = 1 / Math.sqrt(Math.max(1, neighbors.get(cand)?.size ?? 1));
      const p = positions[cand];
      if (p && maxInnerRadius > 0 && Math.abs(Math.hypot(p.x, p.y) - maxInnerRadius) < 1e-3) {
        score += 1.0;
      }
      for (const nbr of intraNbrs) {
        if (ownerByNode.get(nbr) === cand) score += 3.0;
        else if (innerOwnersByNode.get(nbr)?.includes(cand)) score += 1.5;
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
      ownerByNode.set(n.id, bestOwner);
    }
  }

  // Group private satellites of the same inner-ring owner into contiguous blocks
  const blockMembers = new Map<string, ProjectMapLayoutNode[]>();
  const singles: ProjectMapLayoutNode[] = [];
  for (const n of ringNodes) {
    const own = ownerByNode.get(n.id);
    if (own && positions[own]) {
      const list = blockMembers.get(own) ?? [];
      list.push(n);
      blockMembers.set(own, list);
    } else {
      singles.push(n);
    }
  }

  const anchoredBlocks: Array<{ nodes: ProjectMapLayoutNode[]; angle: number; key: string }> = [];
  const floating: ProjectMapLayoutNode[] = [];

  for (const [ownerId, members] of blockMembers.entries()) {
    const p = positions[ownerId];
    const ownerAngle = Math.atan2(p.y, p.x);
    members.sort((a, b) => a.id.localeCompare(b.id));
    anchoredBlocks.push({
      nodes: members,
      angle: normalizeAngle(ownerAngle - START_ANGLE),
      key: ownerId,
    });
  }

  for (const n of singles) {
    const a = desiredAngle(n.id, neighbors, positions);
    if (a === null) {
      floating.push(n);
    } else {
      anchoredBlocks.push({
        nodes: [n],
        angle: normalizeAngle(a - START_ANGLE),
        key: n.id,
      });
    }
  }

  anchoredBlocks.sort((a, b) => a.angle - b.angle || a.key.localeCompare(b.key));
  return [...anchoredBlocks.flatMap((b) => b.nodes), ...floating];
}

/**
 * Rotates the equispaced slots so anchored nodes land as close as possible to their desired angles.
 */
function ringOffset(
  ordered: ProjectMapLayoutNode[],
  neighbors: Map<string, Set<string>>,
  positions: ProjectMapLayoutResult['positions'],
  step: number
): number {
  const residuals: number[] = [];
  ordered.forEach((n, k) => {
    const a = desiredAngle(n.id, neighbors, positions);
    if (a !== null) residuals.push(a - k * step);
  });
  return circularMean(residuals) ?? START_ANGLE;
}

import {
  ConcentricNodeInput,
  ConcentricEdgeInput,
  ConcentricLayoutResult,
  ORBIT_TITLES,
} from './concentricLayout';
import { MAX_DYNAMIC_ORBITS, bucketNodesByDynamicOrbit } from './topologicalOrbits';

/**
 * Adapter that runs the Barycentric Circular-Mean Concentric layout (`computeProjectMapLayout`)
 * on universal `ConcentricNodeInput` / `ConcentricEdgeInput` and returns `ConcentricLayoutResult`.
 */
export function computeConcentricBarycentricLayout(
  visibleNodes: ConcentricNodeInput[],
  visibleEdges: ConcentricEdgeInput[],
  spacing = 1.0,
  customOrbitOrder?: number[],
  orbitDistance?: number,
  minNodeDistance?: number,
  customOrbitTitles?: Record<number, string>
): ConcentricLayoutResult {
  const { effectiveOrder } = bucketNodesByDynamicOrbit(visibleNodes, customOrbitOrder);

  const tierToRingRank = new Map<number, number>();
  effectiveOrder.forEach((tier, idx) => tierToRingRank.set(tier, idx));

  const pmNodes: ProjectMapLayoutNode[] = visibleNodes.map((n) => {
    const ech = Math.max(0, Math.min(MAX_DYNAMIC_ORBITS - 1, Math.floor(n.echelonTier)));
    return {
      id: n.id,
      tier: tierToRingRank.get(ech) ?? ech,
      radius: 28,
    };
  });

  const pmEdges: ProjectMapLayoutEdge[] = visibleEdges
    .filter((e) => e.source && e.target)
    .map((e) => ({ source: e.source, target: e.target }));

  const minArcSpacing = Math.round((minNodeDistance ?? 125) * spacing);
  const radialStep = Math.round((orbitDistance ?? 280) * spacing);

  const pmResult = computeProjectMapLayout(pmNodes, pmEdges, {
    ringGap: radialStep,
    labelSpace: Math.max(24, minArcSpacing - 56),
    firstRingMinRadius: Math.round(110 * spacing),
  });

  const positions = new Map<string, { x: number; y: number }>();
  const nodeAngles = new Map<string, number>();
  const nodeRadii = new Map<string, number>();
  for (const [id, pos] of Object.entries(pmResult.positions)) {
    positions.set(id, { x: Math.round(pos.x), y: Math.round(pos.y) });
    nodeAngles.set(id, Math.atan2(pos.y, pos.x));
    nodeRadii.set(id, Math.hypot(pos.x, pos.y));
  }

  const populatedOrbits: ConcentricLayoutResult['populatedOrbits'] = [];
  const guides: ConcentricLayoutResult['guides'] = [];

  pmResult.rings.forEach((ring, displayIdx) => {
    const origTier = effectiveOrder[ring.tier] ?? ring.tier;
    const title = customOrbitTitles?.[origTier] || ORBIT_TITLES[origTier] || `Tier ${origTier}`;
    const shortLabel = `Orbit ${displayIdx}`;
    const label = `${shortLabel}: ${title}`;
    const r = Math.round(ring.radius);
    populatedOrbits.push({
      levelIndex: origTier,
      label,
      shortLabel,
      title,
      nodeIds: ring.nodeIds,
      radius: r,
    });
    if (r > 0) {
      guides.push({
        levelIndex: origTier,
        radius: r,
        label,
        shortLabel,
        title,
        count: ring.nodeIds.length,
      });
    }
  });

  return {
    positions,
    guides,
    populatedOrbits,
    nodeAngles,
    nodeRadii,
  };
}
