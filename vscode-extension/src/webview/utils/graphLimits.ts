import { useEffect, useState } from 'react';
import { GraphData } from '../../../../proto/types';

export interface GraphRenderLimits {
  /** Maximum nodes before guard triggers (`0` = unlimited). */
  maxNodes: number;
  /** Maximum edges before guard triggers (`0` = unlimited). */
  maxEdges: number;
}

export const DEFAULT_GRAPH_MAX_NODES = 300;
export const DEFAULT_GRAPH_MAX_EDGES = 3000;
export const DEFAULT_MATRIX_MAX_NODES = 160;
export const DEFAULT_MERMAID_MAX_NODES = 160;
export const DEFAULT_MERMAID_MAX_EDGES = 500;

export type GraphRendererProfile = 'canvas' | 'matrix' | 'mermaid';

export interface GraphScopeOption {
  id: string;
  name: string;
  kind?: string;
}

export interface GraphSizeGuardResult {
  isGuarded: boolean;
  isServerGuarded: boolean;
  totalNodes: number;
  totalEdges: number | null;
  maxNodes: number;
  maxEdges: number;
  reason: string;
  canCluster: boolean;
  availableScopes: GraphScopeOption[];
}

export function normalizeGraphLimits(raw?: Partial<GraphRenderLimits> | null): GraphRenderLimits {
  const mn = raw?.maxNodes;
  const me = raw?.maxEdges;
  return {
    maxNodes:
      typeof mn === 'number' && Number.isFinite(mn) && mn >= 0
        ? Math.floor(mn)
        : DEFAULT_GRAPH_MAX_NODES,
    maxEdges:
      typeof me === 'number' && Number.isFinite(me) && me >= 0
        ? Math.floor(me)
        : DEFAULT_GRAPH_MAX_EDGES,
  };
}

export function readInitialGraphLimits(): GraphRenderLimits {
  if (typeof window !== 'undefined') {
    const cfg = (window as unknown as { __CE_CONFIG__?: { graphLimits?: Partial<GraphRenderLimits> } })
      .__CE_CONFIG__;
    if (cfg?.graphLimits) {
      return normalizeGraphLimits(cfg.graphLimits);
    }
  }
  return {
    maxNodes: DEFAULT_GRAPH_MAX_NODES,
    maxEdges: DEFAULT_GRAPH_MAX_EDGES,
  };
}

/**
 * React hook returning the active graph size limits from VS Code configuration,
 * automatically updating when the extension broadcasts `SERVER_CONFIG` or `GRAPH_LIMITS_UPDATED`.
 */
export function useGraphLimits(): GraphRenderLimits {
  const [limits, setLimits] = useState<GraphRenderLimits>(() => readInitialGraphLimits());

  useEffect(() => {
    if (typeof window === 'undefined') return;
    const onMessage = (event: MessageEvent) => {
      const msg = event.data;
      if (!msg || typeof msg !== 'object') return;
      if (
        (msg.type === 'SERVER_CONFIG' || msg.type === 'GRAPH_LIMITS_UPDATED') &&
        msg.graphLimits
      ) {
        const next = normalizeGraphLimits(msg.graphLimits);
        const w = window as unknown as { __CE_CONFIG__?: Record<string, unknown> };
        if (w.__CE_CONFIG__) {
          w.__CE_CONFIG__.graphLimits = next;
        }
        setLimits((prev) =>
          prev.maxNodes === next.maxNodes && prev.maxEdges === next.maxEdges ? prev : next
        );
      }
    };
    window.addEventListener('message', onMessage);
    return () => window.removeEventListener('message', onMessage);
  }, []);

  return limits;
}

/**
 * Computes effective limits for a specific renderer profile (`canvas`, `matrix`, `mermaid`).
 * When user sets `maxNodes = 0` (unlimited), respects unlimited; otherwise caps
 * quadratic/dense renderers (`matrix`, `mermaid`) at stricter safe ceilings.
 */
export function resolveProfileLimits(
  base: GraphRenderLimits,
  profile: GraphRendererProfile = 'canvas'
): GraphRenderLimits {
  if (profile === 'matrix') {
    return {
      maxNodes: base.maxNodes === 0 ? 0 : Math.min(base.maxNodes, DEFAULT_MATRIX_MAX_NODES),
      maxEdges: base.maxEdges,
    };
  }
  if (profile === 'mermaid') {
    return {
      maxNodes: base.maxNodes === 0 ? 0 : Math.min(base.maxNodes, DEFAULT_MERMAID_MAX_NODES),
      maxEdges: base.maxEdges === 0 ? 0 : Math.min(base.maxEdges, DEFAULT_MERMAID_MAX_EDGES),
    };
  }
  return base;
}

export interface GraphQueryTypeFilters {
  hiddenTypes?: string[];
  groupedTypes?: string[];
}

/**
 * Appends `maxNodes`, `maxEdges`, optional `force=true`, and optional server-side
 * `hideTypes` / `groupTypes` query parameters to an HTTP `/api/view` URL.
 */
export function appendGraphLimitParams(
  url: string,
  limits: GraphRenderLimits,
  force = false,
  typeFilters?: GraphQueryTypeFilters
): string {
  const sep = url.includes('?') ? '&' : '?';
  const parts = [`maxNodes=${limits.maxNodes}`, `maxEdges=${limits.maxEdges}`];
  if (force) {
    parts.push('force=true');
  }
  if (typeFilters?.hiddenTypes && typeFilters.hiddenTypes.length > 0) {
    parts.push(`hideTypes=${encodeURIComponent(typeFilters.hiddenTypes.join(','))}`);
  }
  if (typeFilters?.groupedTypes && typeFilters.groupedTypes.length > 0) {
    parts.push(`groupTypes=${encodeURIComponent(typeFilters.groupedTypes.join(','))}`);
  }
  return `${url}${sep}${parts.join('&')}`;
}

/**
 * Extracts available project/scope options from `metadata.availableProjects`, `metadata.allProjects`,
 * or `metadata.projects` (supports both JSON object arrays `{ id, name, kind }` and string arrays).
 */
export function extractAvailableScopesFromGraph(graph: GraphData | null | undefined): GraphScopeOption[] {
  const meta = graph?.metadata;
  if (!meta) return [];

  const parseJson = (raw?: string): GraphScopeOption[] => {
    if (!raw || typeof raw !== 'string') return [];
    try {
      const parsed = JSON.parse(raw);
      if (!Array.isArray(parsed)) return [];
      const out: GraphScopeOption[] = [];
      const seen = new Set<string>();
      for (const item of parsed) {
        if (typeof item === 'string' && item.trim()) {
          const name = item.trim();
          const low = name.toLowerCase();
          if (!seen.has(low)) {
            seen.add(low);
            out.push({ id: name, name });
          }
        } else if (item && typeof item === 'object') {
          const name = String(item.name || item.id || '').trim();
          const id = String(item.id || name).trim();
          const kind = typeof item.kind === 'string' ? item.kind : undefined;
          if (name) {
            const low = name.toLowerCase();
            if (!seen.has(low)) {
              seen.add(low);
              out.push({ id, name, kind });
            }
          }
        }
      }
      out.sort((a, b) => a.name.localeCompare(b.name));
      return out;
    } catch {
      return [];
    }
  };

  const fromAvail = parseJson(meta.availableProjects);
  if (fromAvail.length > 0) return fromAvail;
  const fromAll = parseJson(meta.allProjects);
  if (fromAll.length > 0) return fromAll;
  return parseJson(meta.projects);
}

function parseNonNegInt(raw?: string): number | null {
  if (raw === undefined || raw === null || raw === '') return null;
  const n = Number.parseInt(raw, 10);
  return Number.isFinite(n) && n >= 0 ? n : null;
}

export function isServerGraphTooLarge(graph: GraphData | null | undefined): boolean {
  return graph?.metadata?.graphTooLarge === 'true';
}

/**
 * Evaluates whether a graph should be intercepted by the large-graph guard
 * (either because the server already short-circuited it with `graphTooLarge="true"`,
 * or because the client-side visible counts exceed the profile limits).
 */
export function evaluateGraphSizeGuard(params: {
  graph?: GraphData | null;
  nodeCount: number;
  edgeCount: number;
  limits: GraphRenderLimits;
  profile?: GraphRendererProfile;
  forceBypass?: boolean;
}): GraphSizeGuardResult {
  const {
    graph,
    nodeCount,
    edgeCount,
    limits,
    profile = 'canvas',
    forceBypass = false,
  } = params;

  const eff = resolveProfileLimits(limits, profile);
  const meta = graph?.metadata;
  const availableScopes = extractAvailableScopesFromGraph(graph);
  const canCluster =
    meta?.autoClusterEligible === 'true' && meta?.isClustered !== 'true';

  if (meta?.graphTooLarge === 'true') {
    const serverNodes = parseNonNegInt(meta.totalNodes) ?? nodeCount;
    const serverEdges = parseNonNegInt(meta.totalEdges);
    const serverMaxNodes = parseNonNegInt(meta.maxNodes) ?? eff.maxNodes;
    const serverMaxEdges = parseNonNegInt(meta.maxEdges) ?? eff.maxEdges;
    const reason =
      meta.tooLargeReason ||
      `Graph has ${serverNodes.toLocaleString()} nodes${
        serverEdges !== null ? ` and ${serverEdges.toLocaleString()} edges` : ''
      }, exceeding visual limit (${serverMaxNodes} nodes).`;
    return {
      isGuarded: true,
      isServerGuarded: true,
      totalNodes: serverNodes,
      totalEdges: serverEdges,
      maxNodes: serverMaxNodes,
      maxEdges: serverMaxEdges,
      reason,
      canCluster,
      availableScopes,
    };
  }

  if (forceBypass) {
    return {
      isGuarded: false,
      isServerGuarded: false,
      totalNodes: nodeCount,
      totalEdges: edgeCount,
      maxNodes: eff.maxNodes,
      maxEdges: eff.maxEdges,
      reason: '',
      canCluster,
      availableScopes,
    };
  }

  const nodesOver = eff.maxNodes > 0 && nodeCount > eff.maxNodes;
  const edgesOver = eff.maxEdges > 0 && edgeCount > eff.maxEdges;

  if (!nodesOver && !edgesOver) {
    return {
      isGuarded: false,
      isServerGuarded: false,
      totalNodes: nodeCount,
      totalEdges: edgeCount,
      maxNodes: eff.maxNodes,
      maxEdges: eff.maxEdges,
      reason: '',
      canCluster,
      availableScopes,
    };
  }

  let reason: string;
  if (profile === 'matrix') {
    const cells = nodeCount * nodeCount;
    reason = `Matrix has ${nodeCount.toLocaleString()} rows × columns (${cells.toLocaleString()} cells), exceeding the matrix limit of ${eff.maxNodes} items. Narrow with search or clusters.`;
  } else if (profile === 'mermaid') {
    reason = nodesOver
      ? `Mermaid diagram has ${nodeCount.toLocaleString()} nodes (${edgeCount.toLocaleString()} edges), exceeding the readable Mermaid limit of ${eff.maxNodes} nodes.`
      : `Mermaid diagram has ${edgeCount.toLocaleString()} edges (${nodeCount.toLocaleString()} nodes), exceeding the readable Mermaid limit of ${eff.maxEdges} edges.`;
  } else if (nodesOver && edgesOver) {
    reason = `Graph has ${nodeCount.toLocaleString()} nodes and ${edgeCount.toLocaleString()} edges, exceeding visual limits (${eff.maxNodes} nodes / ${eff.maxEdges} edges).`;
  } else if (nodesOver) {
    reason = `Graph has ${nodeCount.toLocaleString()} nodes (${edgeCount.toLocaleString()} edges), exceeding the visual limit of ${eff.maxNodes} nodes.`;
  } else {
    reason = `Graph has ${edgeCount.toLocaleString()} edges (${nodeCount.toLocaleString()} nodes), exceeding the visual limit of ${eff.maxEdges} edges.`;
  }

  return {
    isGuarded: true,
    isServerGuarded: false,
    totalNodes: nodeCount,
    totalEdges: edgeCount,
    maxNodes: eff.maxNodes,
    maxEdges: eff.maxEdges,
    reason,
    canCluster,
    availableScopes,
  };
}

/**
 * Estimates node and edge declarations in a Mermaid flowchart source string
 * before passing it to `mermaid.render()`.
 */
export function estimateMermaidGraphSize(source: string): { nodes: number; edges: number } {
  if (!source) return { nodes: 0, edges: 0 };
  let edges = 0;
  const nodeIds = new Set<string>();
  const lines = source.split(/\r?\n/);
  const edgePattern = /-->|-\.->|==>|---|<-->|o--o|x--x/;
  const nodeDeclPattern = /^\s*([A-Za-z0-9_:-]+)\s*(\[|\(|\{|\[\[|\[\(|\(\(|>)/;

  for (const rawLine of lines) {
    const line = rawLine.trim();
    if (
      !line ||
      line.startsWith('%%') ||
      line.startsWith('flowchart') ||
      line.startsWith('graph ') ||
      line.startsWith('subgraph ') ||
      line === 'end' ||
      line.startsWith('classDef ') ||
      line.startsWith('class ') ||
      line.startsWith('style ') ||
      line.startsWith('linkStyle ')
    ) {
      continue;
    }
    if (edgePattern.test(line)) {
      edges++;
    } else {
      const m = nodeDeclPattern.exec(line);
      if (m && m[1]) {
        nodeIds.add(m[1]);
      }
    }
  }
  return { nodes: nodeIds.size, edges };
}
