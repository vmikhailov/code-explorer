import { GraphData, GraphEdge, GraphNode } from '../../../../proto/types';
import { TierDefinition } from '../layout/swimlanesLayout';

export type ProjectDependenciesEdgeMode = 'manifest' | 'calls';

export interface ProjectCallEdgeRecord {
  source: string;
  target: string;
  callCount: number;
  typeRefCount: number;
}

export interface ProjectDependenciesFilterOptions {
  edgeMode: ProjectDependenciesEdgeMode;
  minCalls: number;
  includeTypeRefs: boolean;
  hideIsolated: boolean;
  hideWiringOnly: boolean;
  hideTests: boolean;
  cyclesOnly: boolean;
}

export interface ProjectDependenciesDisplayResult {
  graph: GraphData | null;
  cycleCount: number;
  cycleNodeIds: Set<string>;
  totalCallsSum: number;
  wiringOnlyCount: number;
  maxCallWeight: number;
  hasAnyCallEdges: boolean;
}

export const PROJECT_DEP_TIERS: TierDefinition[] = [
  { tier: 0, title: 'Entry Points & Applications', color: '#38bdf8' },
  { tier: 1, title: 'First-Layer Dependencies', color: '#a78bfa' },
  { tier: 2, title: 'Second-Layer Services & Modules', color: '#34d399' },
  { tier: 3, title: 'Core, Foundation & Internal Projects', color: '#fbbf24' },
  { tier: 4, title: 'Test & Verification Suites', color: '#059669' },
  { tier: 5, title: 'External Packages', color: '#94a3b8' },
];

export const PROJECT_CALLS_TIERS: TierDefinition[] = [
  { tier: 0, title: 'Entry Points & Applications', color: '#38bdf8' },
  { tier: 1, title: 'Direct Call Targets (1 Hop)', color: '#a78bfa' },
  { tier: 2, title: 'Secondary Call Targets (2 Hops)', color: '#34d399' },
  { tier: 3, title: 'Core Libraries & Plugins', color: '#fbbf24' },
  { tier: 4, title: 'Test & Verification Suites', color: '#059669' },
  { tier: 5, title: 'External Packages', color: '#94a3b8' },
];

export function isPackageNode(n: GraphNode): boolean {
  return String(n.kind) === 'Package' || n.properties?.entity_kind === 'Package';
}

export function isTestProjectNode(n: GraphNode): boolean {
  return (
    n.properties?.is_test === 'true' ||
    String(n.kind) === 'TestSuite' ||
    n.properties?.entity_kind === 'Test'
  );
}

export function parseProjectCallEdges(data: GraphData | null): ProjectCallEdgeRecord[] {
  const raw = data?.metadata?.call_edges_json;
  if (!raw || typeof raw !== 'string') return [];
  try {
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const out: ProjectCallEdgeRecord[] = [];
    for (const item of parsed) {
      if (!item || typeof item !== 'object') continue;
      const source = typeof item.source === 'string' ? item.source : '';
      const target = typeof item.target === 'string' ? item.target : '';
      const callCount = Math.max(0, Number(item.callCount ?? 0) || 0);
      const typeRefCount = Math.max(0, Number(item.typeRefCount ?? 0) || 0);
      if (source && target && source !== target && (callCount > 0 || typeRefCount > 0)) {
        out.push({ source, target, callCount, typeRefCount });
      }
    }
    return out;
  } catch {
    return [];
  }
}

export function findTarjanCycles(nodes: GraphNode[], edges: GraphEdge[]): string[][] {
  const adj = new Map<string, string[]>();
  for (const n of nodes) adj.set(n.id, []);
  for (const e of edges) {
    if (e.source !== e.target && adj.has(e.source) && adj.has(e.target)) {
      adj.get(e.source)!.push(e.target);
    }
  }

  let index = 0;
  const indices = new Map<string, number>();
  const lowlink = new Map<string, number>();
  const onStack = new Set<string>();
  const stack: string[] = [];
  const cycles: string[][] = [];

  const strongConnect = (v: string) => {
    indices.set(v, index);
    lowlink.set(v, index);
    index += 1;
    stack.push(v);
    onStack.add(v);

    for (const w of adj.get(v) ?? []) {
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
      if (comp.length > 1) cycles.push(comp);
    }
  };

  for (const n of nodes) {
    if (!indices.has(n.id)) strongConnect(n.id);
  }
  return cycles;
}

/**
 * Recomputes topological BFS orbital tiers (`0..5`), fan-in, fan-out, and cycle metadata
 * over an active `(nodes, edges)` graph. Always places `App`, `Ingress`, root `CliTool`
 * (`prodIn === 0`), and top-level `Service`/`Worker` (`prodIn === 0 && prodOut > 0`) on Orbit 0.
 */
export function assignProjectOrbitTiers(
  nodes: GraphNode[],
  edges: GraphEdge[],
  tiers: TierDefinition[],
  forceRecompute: boolean
): { nodes: GraphNode[]; edges: GraphEdge[]; cycleCount: number; cycleNodeIds: Set<string> } {
  const fanIn = new Map<string, number>();
  const fanOut = new Map<string, number>();
  const prodIn = new Map<string, number>();
  const prodOut = new Map<string, number>();
  const prodAdj = new Map<string, string[]>();
  const nodeById = new Map<string, GraphNode>();

  for (const n of nodes) {
    nodeById.set(n.id, n);
    fanIn.set(n.id, 0);
    fanOut.set(n.id, 0);
    prodIn.set(n.id, 0);
    prodOut.set(n.id, 0);
    prodAdj.set(n.id, []);
  }

  for (const e of edges) {
    if (e.source === e.target) continue;
    if (!nodeById.has(e.source) || !nodeById.has(e.target)) continue;
    fanOut.set(e.source, (fanOut.get(e.source) ?? 0) + 1);
    fanIn.set(e.target, (fanIn.get(e.target) ?? 0) + 1);
    const sNode = nodeById.get(e.source)!;
    const tNode = nodeById.get(e.target)!;
    if (!isTestProjectNode(sNode) && !isTestProjectNode(tNode) && !isPackageNode(sNode) && !isPackageNode(tNode)) {
      prodOut.set(e.source, (prodOut.get(e.source) ?? 0) + 1);
      prodIn.set(e.target, (prodIn.get(e.target) ?? 0) + 1);
      prodAdj.get(e.source)!.push(e.target);
    }
  }

  const nonTestProdNodes = nodes.filter((n) => !isTestProjectNode(n) && !isPackageNode(n));
  let entryRoots = nonTestProdNodes
    .filter((n) => {
      const k = String(n.kind);
      const isApp = k === 'App' || k === 'Ingress' || k === 'FrontendApp' || n.properties?.entity_kind === 'App';
      const inC = prodIn.get(n.id) ?? 0;
      const outC = prodOut.get(n.id) ?? 0;
      const isRootCli = k === 'CliTool' && inC === 0;
      const isRootWorkload = (k === 'Service' || k === 'Worker') && inC === 0 && outC > 0;
      return isApp || isRootCli || isRootWorkload;
    })
    .map((n) => n.id);

  if (entryRoots.length === 0) {
    const workloads = nonTestProdNodes.filter(
      (n) => String(n.kind) === 'Service' || String(n.kind) === 'CliTool' || String(n.kind) === 'Worker'
    );
    entryRoots = workloads
      .filter((n) => (prodIn.get(n.id) ?? 0) === 0 && (prodOut.get(n.id) ?? 0) > 0)
      .map((n) => n.id);
    if (entryRoots.length === 0) {
      entryRoots = workloads.filter((n) => (prodIn.get(n.id) ?? 0) === 0).map((n) => n.id);
    }
    if (entryRoots.length === 0 && workloads.length > 0) {
      entryRoots = workloads.map((n) => n.id);
    }
  }

  if (entryRoots.length === 0 && nonTestProdNodes.length > 0) {
    entryRoots = nonTestProdNodes
      .filter((n) => (prodIn.get(n.id) ?? 0) === 0 && (prodOut.get(n.id) ?? 0) > 0)
      .map((n) => n.id);
  }

  const bfsDepth = new Map<string, number>();
  const queue: string[] = [];
  for (const rId of entryRoots) {
    if (!bfsDepth.has(rId)) {
      bfsDepth.set(rId, 0);
      queue.push(rId);
    }
  }
  while (queue.length > 0) {
    const curr = queue.shift()!;
    const nextDepth = (bfsDepth.get(curr) ?? 0) + 1;
    for (const nextId of prodAdj.get(curr) ?? []) {
      if (!bfsDepth.has(nextId)) {
        bfsDepth.set(nextId, nextDepth);
        queue.push(nextId);
      }
    }
  }

  const cycles = findTarjanCycles(nodes, edges);
  const cycleNodeToGroup = new Map<string, string>();
  cycles.forEach((comp, idx) => {
    const label = `cycle-${idx + 1}`;
    for (const nid of comp) cycleNodeToGroup.set(nid, label);
  });

  const enrichedNodes: GraphNode[] = nodes.map((n) => {
    const p: Record<string, string> = { ...(n.properties ?? {}) };
    p.fan_in = String(fanIn.get(n.id) ?? 0);
    p.fan_out = String(fanOut.get(n.id) ?? 0);

    const cg = cycleNodeToGroup.get(n.id);
    if (cg) {
      p.in_cycle = 'true';
      p.cycle_group = cg;
    } else {
      delete p.in_cycle;
      delete p.cycle_group;
    }

    const rawKind = String(n.kind || 'Project');
    const isPkg = isPackageNode(n);
    const isTest = isTestProjectNode(n);

    if (forceRecompute || p.tier === undefined || p.tier === '') {
      let tier = 3;
      if (isPkg) tier = 5;
      else if (isTest) tier = 4;
      else if (bfsDepth.has(n.id)) {
        const d = bfsDepth.get(n.id)!;
        tier = d === 0 ? 0 : d === 1 ? 1 : d === 2 ? 2 : 3;
      }
      const tierDef = tiers.find((t) => t.tier === tier);
      p.tier = String(tier);
      p.tier_label = tierDef?.title ?? `Orbit ${tier}`;
    }

    const mappedKind = isPkg || rawKind === 'Project' ? 'Library' : n.kind;
    return {
      ...n,
      kind: mappedKind,
      properties: p,
    };
  });

  const enrichedEdges: GraphEdge[] = edges.map((e) => {
    const p: Record<string, string> = { ...(e.properties ?? {}) };
    const sg = cycleNodeToGroup.get(e.source);
    const tg = cycleNodeToGroup.get(e.target);
    if (sg && sg === tg) {
      p.in_cycle = 'true';
      p.cycle_group = sg;
    } else {
      delete p.in_cycle;
      delete p.cycle_group;
    }
    return {
      ...e,
      properties: p,
    };
  });

  return {
    nodes: enrichedNodes,
    edges: enrichedEdges,
    cycleCount: cycles.length,
    cycleNodeIds: new Set(cycleNodeToGroup.keys()),
  };
}

export function buildProjectDependenciesDisplayGraph(
  rawGraph: GraphData | null,
  opts: ProjectDependenciesFilterOptions
): ProjectDependenciesDisplayResult {
  if (!rawGraph) {
    return {
      graph: null,
      cycleCount: 0,
      cycleNodeIds: new Set(),
      totalCallsSum: 0,
      wiringOnlyCount: 0,
      maxCallWeight: 0,
      hasAnyCallEdges: false,
    };
  }

  const allCallEdges = parseProjectCallEdges(rawGraph);
  const effectiveMinCalls = Math.max(1, Math.floor(opts.minCalls || 1));

  const edgeWeight = (c: ProjectCallEdgeRecord) =>
    opts.includeTypeRefs ? c.callCount + c.typeRefCount : c.callCount;

  const maxCallWeight = allCallEdges.reduce((mx, c) => Math.max(mx, edgeWeight(c)), 0);
  const hasAnyCallEdges = allCallEdges.some((c) => edgeWeight(c) > 0);

  // Filter base nodes (hideTests; also omit external Package nodes in Calls mode)
  let baseNodes = (rawGraph.nodes ?? []).filter((n) => {
    if (opts.hideTests && isTestProjectNode(n)) return false;
    if (opts.edgeMode === 'calls' && isPackageNode(n)) return false;
    return true;
  });
  const baseNodeIds = new Set(baseNodes.map((n) => n.id));

  let activeEdges: GraphEdge[] = [];
  let totalCallsSum = 0;
  let wiringOnlyCount = 0;

  if (opts.edgeMode === 'calls') {
    for (const ce of allCallEdges) {
      if (!baseNodeIds.has(ce.source) || !baseNodeIds.has(ce.target)) continue;
      const weight = edgeWeight(ce);
      if (weight < effectiveMinCalls) continue;
      totalCallsSum += weight;
      const label =
        opts.includeTypeRefs && ce.typeRefCount > 0 && ce.callCount === 0
          ? `${ce.typeRefCount} type${ce.typeRefCount === 1 ? '' : 's'}`
          : weight === 1
          ? '1 call'
          : `${weight} calls`;
      activeEdges.push({
        id: `${ce.source}->${ce.target}:CALLS`,
        source: ce.source,
        target: ce.target,
        kind: 'CALLS',
        category: 'service_call',
        properties: {
          call_count: String(weight),
          direct_call_count: String(ce.callCount),
          type_ref_count: String(ce.typeRefCount),
          call_weight_scaled: 'true',
          label,
        },
      });
    }

    if (opts.hideIsolated && activeEdges.length > 0) {
      const connected = new Set<string>();
      for (const e of activeEdges) {
        connected.add(e.source);
        connected.add(e.target);
      }
      baseNodes = baseNodes.filter((n) => connected.has(n.id));
    }
  } else {
    for (const e of rawGraph.edges ?? []) {
      if (!baseNodeIds.has(e.source) || !baseNodeIds.has(e.target)) continue;
      const dc = Number(e.properties?.direct_call_count ?? 0) || 0;
      const tr = Number(e.properties?.type_ref_count ?? 0) || 0;
      const hasCallMetric = e.properties?.direct_call_count !== undefined;
      const isWiringOnly =
        hasCallMetric && e.kind === 'DEPENDS_ON' && dc === 0 && tr === 0;
      if (isWiringOnly) {
        wiringOnlyCount += 1;
        if (opts.hideWiringOnly) continue;
      }
      totalCallsSum += dc;
      activeEdges.push({
        ...e,
        properties: {
          ...(e.properties ?? {}),
          ...(isWiringOnly ? { wiring_only: 'true' } : {}),
        },
      });
    }
  }

  const tierDefs = opts.edgeMode === 'calls' ? PROJECT_CALLS_TIERS : PROJECT_DEP_TIERS;
  const computed = assignProjectOrbitTiers(
    baseNodes,
    activeEdges,
    tierDefs,
    opts.edgeMode === 'calls' || opts.hideWiringOnly
  );

  let finalNodes = computed.nodes;
  let finalEdges = computed.edges;

  if (opts.cyclesOnly) {
    finalNodes = finalNodes.filter((n) => n.properties?.in_cycle === 'true');
    const keepIds = new Set(finalNodes.map((n) => n.id));
    finalEdges = finalEdges.filter(
      (e) => keepIds.has(e.source) && keepIds.has(e.target) && e.properties?.in_cycle === 'true'
    );
  }

  return {
    graph: {
      ...rawGraph,
      nodes: finalNodes,
      edges: finalEdges,
      metadata: {
        ...(rawGraph.metadata ?? {}),
        cycle_count: String(computed.cycleCount),
      },
    },
    cycleCount: computed.cycleCount,
    cycleNodeIds: computed.cycleNodeIds,
    totalCallsSum,
    wiringOnlyCount,
    maxCallWeight,
    hasAnyCallEdges,
  };
}
