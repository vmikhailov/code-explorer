import { ORBIT_TITLES } from './concentricLayout';

/**
 * Workspace-level description of how concentric orbits are arranged.
 *
 * `orbits` lists orbits from the center outward. Each entry holds the echelon tiers that share
 * that orbit, so a merged orbit is simply an entry with more than one tier and adjacency is
 * guaranteed by construction. `kindTiers` moves a whole class of entities (for example every
 * `Topic`) onto the orbit that contains the given tier.
 */
export interface OrbitConfig {
  version: 1;
  orbits: number[][];
  kindTiers: Record<string, number>;
}

export const ALL_ORBIT_TIERS = [0, 1, 2, 3, 4, 5] as const;

/** Entry points, First echelon, Messaging, Second echelon, External services & libraries, Databases. */
export const DEFAULT_ORBIT_CONFIG: OrbitConfig = {
  version: 1,
  orbits: [[0], [1], [2], [3], [4], [5]],
  kindTiers: {},
};

const isTier = (v: unknown): v is number =>
  typeof v === 'number' && Number.isInteger(v) && v >= 0 && v <= 9;

export function cloneOrbitConfig(cfg: OrbitConfig): OrbitConfig {
  return {
    version: 1,
    orbits: cfg.orbits.map((o) => [...o]),
    kindTiers: { ...cfg.kindTiers },
  };
}

/** Accepts anything read from disk and returns a config that is always safe to use. */
export function sanitizeOrbitConfig(raw: unknown): OrbitConfig {
  const src = (raw && typeof raw === 'object' ? raw : {}) as Partial<OrbitConfig>;
  const seen = new Set<number>();
  const orbits: number[][] = [];

  if (Array.isArray(src.orbits)) {
    for (const entry of src.orbits) {
      if (!Array.isArray(entry)) continue;
      const tiers: number[] = [];
      for (const t of entry) {
        if (isTier(t) && !seen.has(t)) {
          seen.add(t);
          tiers.push(t);
        }
      }
      if (tiers.length > 0) orbits.push(tiers);
    }
  }

  if (orbits.length === 0) {
    return cloneOrbitConfig(DEFAULT_ORBIT_CONFIG);
  }

  for (const t of ALL_ORBIT_TIERS) {
    if (!seen.has(t)) orbits.push([t]);
  }

  const kindTiers: Record<string, number> = {};
  if (src.kindTiers && typeof src.kindTiers === 'object') {
    for (const [kind, tier] of Object.entries(src.kindTiers)) {
      if (isTier(tier)) kindTiers[kind] = tier;
    }
  }

  return { version: 1, orbits, kindTiers };
}

export function isDefaultOrbitConfig(cfg: OrbitConfig): boolean {
  return JSON.stringify(cfg) === JSON.stringify(DEFAULT_ORBIT_CONFIG);
}

/** The tier that identifies the orbit containing `tier` (the first tier of its entry). */
export function orbitRepresentative(cfg: OrbitConfig, tier: number): number {
  const entry = cfg.orbits.find((o) => o.includes(tier));
  return entry ? entry[0] : tier;
}

/** Orbit a node belongs to: a kind override wins over the computed echelon tier. */
export function effectiveOrbitTier(cfg: OrbitConfig, kind: string | undefined, baseTier: number): number {
  const override = kind ? cfg.kindTiers[kind] : undefined;
  return orbitRepresentative(cfg, override ?? baseTier);
}

/** Orbit representatives from the center outward, in the shape layouts accept as a custom order. */
export function orbitOrder(cfg: OrbitConfig): number[] {
  return cfg.orbits.map((o) => o[0]);
}

export function orbitTitle(tiers: number[], customTitles?: Record<number, string>): string {
  const titles: string[] = [];
  for (const t of tiers) {
    const title = customTitles?.[t] || ORBIT_TITLES[t] || `Tier ${t}`;
    if (!titles.includes(title)) titles.push(title);
  }
  return titles.join(' + ');
}

/** Merges the contiguous orbits `fromIndex..toIndex` (inclusive) into a single orbit. */
export function mergeOrbits(cfg: OrbitConfig, fromIndex: number, toIndex: number): OrbitConfig {
  const lo = Math.max(0, Math.min(fromIndex, toIndex));
  const hi = Math.min(cfg.orbits.length - 1, Math.max(fromIndex, toIndex));
  if (hi <= lo) return cfg;
  const next = cloneOrbitConfig(cfg);
  const merged = next.orbits.slice(lo, hi + 1).flat();
  next.orbits.splice(lo, hi - lo + 1, merged);
  return next;
}

export function splitOrbit(cfg: OrbitConfig, index: number): OrbitConfig {
  const entry = cfg.orbits[index];
  if (!entry || entry.length < 2) return cfg;
  const next = cloneOrbitConfig(cfg);
  next.orbits.splice(index, 1, ...entry.map((t) => [t]));
  return next;
}

export function moveOrbit(cfg: OrbitConfig, fromIndex: number, toIndex: number): OrbitConfig {
  if (
    fromIndex === toIndex ||
    fromIndex < 0 ||
    toIndex < 0 ||
    fromIndex >= cfg.orbits.length ||
    toIndex >= cfg.orbits.length
  ) {
    return cfg;
  }
  const next = cloneOrbitConfig(cfg);
  const [moved] = next.orbits.splice(fromIndex, 1);
  next.orbits.splice(toIndex, 0, moved);
  return next;
}

/** Sends every entity of `kind` to the orbit containing `tier`; `null` removes the override. */
export function moveKindToOrbit(cfg: OrbitConfig, kind: string, tier: number | null): OrbitConfig {
  const next = cloneOrbitConfig(cfg);
  if (tier === null) {
    delete next.kindTiers[kind];
  } else {
    next.kindTiers[kind] = tier;
  }
  return next;
}

export const DEFAULT_SPARSE_ORBIT_MERGE_THRESHOLD = 10;
export const DEFAULT_SPARSE_RING_NODE_LIMIT = 3;

export interface CompactOrbitNodeInput {
  kind?: string;
  echelonTier: number;
}

/**
 * Automatically merges adjacent populated orbits when:
 * - at least one of the two rings is sparse (`<= sparseRingLimit`, default 3 nodes), AND
 * - their combined node count is `<= maxCombinedNodes` (default 10),
 * while:
 * - keeping a single-node Orbit 0 center hub (`r = 0`, e.g. Gateway/App) anchored at the center,
 * - never collapsing a multi-tier architecture down to a single flat ring (`populated.length > 2`),
 * - preserving strict ascending radial order (including dynamically appended high tiers > 5).
 *
 * Empty (unpopulated) tiers between merged orbits are NOT folded into the merged orbit array,
 * so merged orbit titles and legend rows only reflect actually populated tiers.
 */
export function compactSparseOrbits(
  baseConfig: OrbitConfig,
  nodes: ReadonlyArray<CompactOrbitNodeInput>,
  maxCombinedNodes = DEFAULT_SPARSE_ORBIT_MERGE_THRESHOLD,
  sparseRingLimit = DEFAULT_SPARSE_RING_NODE_LIMIT
): OrbitConfig {
  if (maxCombinedNodes <= 1 || nodes.length === 0) {
    return baseConfig;
  }

  const working = cloneOrbitConfig(baseConfig);
  const knownTiers = new Set(working.orbits.flat());
  const nodeTiers: number[] = [];

  const appendedHighTiers: number[] = [];

  for (const n of nodes) {
    const rawTier =
      n.kind && n.kind in working.kindTiers ? working.kindTiers[n.kind] : Math.floor(n.echelonTier);
    const clamped = Math.max(0, Math.min(9, Number.isFinite(rawTier) ? rawTier : 0));
    nodeTiers.push(clamped);
    if (!knownTiers.has(clamped)) {
      knownTiers.add(clamped);
      appendedHighTiers.push(clamped);
    }
  }

  // Keep any dynamically appended high tiers (>5) ordered strictly ascending at the outer edge
  // so Databases (e.g. tier 7) can never be placed inside Libraries (e.g. tier 6) by input order.
  appendedHighTiers.sort((a, b) => a - b);
  for (const t of appendedHighTiers) {
    working.orbits.push([t]);
  }
  const countByTier = new Map<number, number>();
  for (const t of nodeTiers) {
    countByTier.set(t, (countByTier.get(t) ?? 0) + 1);
  }

  const countOrbit = (tiers: number[]): number => {
    let total = 0;
    for (const t of tiers) total += countByTier.get(t) ?? 0;
    return total;
  };

  while (true) {
    const populated: Array<{ orbitIdx: number; count: number }> = [];
    for (let i = 0; i < working.orbits.length; i++) {
      const c = countOrbit(working.orbits[i]);
      if (c > 0) populated.push({ orbitIdx: i, count: c });
    }
    if (populated.length <= 2) break;

    let bestPairIdx = -1;
    let bestCombined = Infinity;
    for (let p = 0; p < populated.length - 1; p++) {
      // Never swallow a single-node center hub (e.g. API Gateway at r = 0) into Orbit 1
      if (p === 0 && populated[0].count === 1) continue;
      const a = populated[p].count;
      const b = populated[p + 1].count;
      if (Math.min(a, b) > sparseRingLimit) continue;
      const combined = a + b;
      // Tie-break `<=` prefers outer pairs so inner domain/service rings stay distinct when sums tie
      if (combined <= maxCombinedNodes && combined <= bestCombined) {
        bestCombined = combined;
        bestPairIdx = p;
      }
    }

    if (bestPairIdx < 0) break;

    const fromIdx = populated[bestPairIdx].orbitIdx;
    const toIdx = populated[bestPairIdx + 1].orbitIdx;
    working.orbits[fromIdx] = [...working.orbits[fromIdx], ...working.orbits[toIdx]];
    working.orbits.splice(toIdx, 1);
  }

  return working;
}
