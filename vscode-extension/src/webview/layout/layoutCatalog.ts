/**
 * Canonical catalog separating Diagram Type (representation) from Layout Algorithm.
 * All labels are strictly plain text (no color emojis) — outline SVG icons are rendered
 * beside controls via `Icons.tsx`.
 */

import type { DomainLayoutName } from '../domain/types';

export type DiagramTypeId = 'concentric' | 'orbital-3d' | 'swimlanes' | 'network' | 'mermaid';

export interface DiagramTypeOption {
  id: DiagramTypeId;
  label: string;
  description: string;
}

export interface LayoutAlgorithmOption {
  id: DomainLayoutName;
  label: string;
  description: string;
}

export const DIAGRAM_TYPE_OPTIONS: readonly DiagramTypeOption[] = [
  { id: 'concentric', label: 'Concentric', description: '2D concentric orbital rings' },
  { id: 'orbital-3d', label: '3D Orbital', description: 'Interactive 3D orbital constellation' },
  { id: 'swimlanes', label: 'Swimlanes', description: 'Horizontal tier swimlanes pipeline' },
  { id: 'network', label: 'Network', description: 'Free-form graph layouts (Dagre, Force, Islands, Hive)' },
  { id: 'mermaid', label: 'Mermaid', description: 'Exportable Mermaid flowchart diagram' },
] as const;

export const CONCENTRIC_ALGORITHM_OPTIONS: readonly LayoutAlgorithmOption[] = [
  { id: 'concentric', label: 'Flow (Entrypoints in Center)', description: 'Topological depth outward from entrypoints' },
  { id: 'concentric-gravity', label: 'Gravity Core (Hub in Center)', description: 'Dominant weighted hub in center, active ring around, satellites outside' },
  { id: 'concentric-onion', label: 'Onion (Sinks in Center)', description: 'Inverted topology — foundations/sinks in center, entrypoints outside' },
  { id: 'concentric-centrality', label: 'Centrality Rings (PageRank)', description: 'Undirected core-periphery rings by composite centrality' },
  { id: 'concentric-backbone', label: 'Radial Backbone (Tree)', description: 'Maximum-weight spanning tree with proportional branch wedges' },
  { id: 'concentric-barycentric', label: 'Barycentric (Crossing Min)', description: 'Barycentric circular ordering minimizing crossings' },
  { id: 'concentric-polar-force', label: 'Polar Force', description: 'Spring-relaxed angular placement along concentric rings' },
  { id: 'concentric-equispaced', label: 'Equispaced', description: 'Strict uniform angular spacing per ring' },
  { id: 'concentric-sectors', label: 'Domain Sectors', description: 'Angular wedges grouped by business domain' },
] as const;

export const NETWORK_ALGORITHM_OPTIONS: readonly LayoutAlgorithmOption[] = [
  { id: 'dagre', label: 'Dagre (Hierarchy)', description: 'Layered directed acyclic graph flow' },
  { id: 'cose', label: 'CoSE (Force-Directed)', description: 'Compound spring-embedder physics layout' },
  { id: 'clusters', label: 'Domain Islands', description: 'Bounded context cluster islands' },
  { id: 'hive', label: 'Hive Plot', description: 'Multi-axis radial role projection' },
] as const;

export const ALL_VALID_DOMAIN_LAYOUTS: ReadonlySet<DomainLayoutName> = new Set<DomainLayoutName>([
  'concentric',
  'concentric-gravity',
  'concentric-onion',
  'concentric-centrality',
  'concentric-backbone',
  'concentric-equispaced',
  'concentric-barycentric',
  'concentric-polar-force',
  'concentric-sectors',
  'swimlanes',
  'clusters',
  'hive',
  'matrix',
  'cose',
  'dagre',
  'mermaid',
  'orbital-3d',
]);

export function isConcentricAlgorithm(layout: DomainLayoutName): boolean {
  return layout.startsWith('concentric');
}

export function isNetworkAlgorithm(layout: DomainLayoutName): boolean {
  return layout === 'dagre' || layout === 'cose' || layout === 'clusters' || layout === 'hive';
}

export function diagramTypeForLayout(layout: DomainLayoutName): DiagramTypeId {
  if (layout === 'orbital-3d') return 'orbital-3d';
  if (layout === 'swimlanes') return 'swimlanes';
  if (layout === 'mermaid') return 'mermaid';
  if (isNetworkAlgorithm(layout)) return 'network';
  return 'concentric';
}

export function getDiagramTypeOptions(
  allowedLayouts?: ReadonlyArray<{ id: DomainLayoutName; label?: string }>,
  supportsNetworkExtras = true
): DiagramTypeOption[] {
  if (!allowedLayouts || allowedLayouts.length === 0) {
    return [...DIAGRAM_TYPE_OPTIONS];
  }
  const allowedSet = new Set(allowedLayouts.map((l) => l.id));
  return DIAGRAM_TYPE_OPTIONS.filter((dt) => {
    if (dt.id === 'concentric') {
      return CONCENTRIC_ALGORITHM_OPTIONS.some((a) => allowedSet.has(a.id));
    }
    if (dt.id === 'network') {
      return NETWORK_ALGORITHM_OPTIONS.some(
        (a) => allowedSet.has(a.id) && (supportsNetworkExtras || (a.id !== 'clusters' && a.id !== 'hive'))
      );
    }
    return allowedSet.has(dt.id as DomainLayoutName);
  });
}

export function getAlgorithmOptionsForDiagramType(
  diagramType: DiagramTypeId,
  options?: {
    includeDomainSectors?: boolean;
    includeNetworkExtras?: boolean;
    allowedLayouts?: ReadonlyArray<{ id: DomainLayoutName; label?: string }>;
  }
): LayoutAlgorithmOption[] {
  const includeSectors = options?.includeDomainSectors ?? false;
  const includeNetworkExtras = options?.includeNetworkExtras ?? false;
  const allowedSet =
    options?.allowedLayouts && options.allowedLayouts.length > 0
      ? new Set(options.allowedLayouts.map((l) => l.id))
      : null;

  if (diagramType === 'concentric') {
    return CONCENTRIC_ALGORITHM_OPTIONS.filter((opt) => {
      if (opt.id === 'concentric-sectors' && !includeSectors) return false;
      if (allowedSet && !allowedSet.has(opt.id)) return false;
      return true;
    });
  }
  if (diagramType === 'network') {
    return NETWORK_ALGORITHM_OPTIONS.filter((opt) => {
      if ((opt.id === 'clusters' || opt.id === 'hive') && !includeNetworkExtras) return false;
      if (allowedSet && !allowedSet.has(opt.id)) return false;
      return true;
    });
  }
  return [];
}

/** True when the layout algorithm computes its own ring structure rather than using `orbitCfg` tiers. */
export function isSelfLayeredConcentric(layout: DomainLayoutName): boolean {
  return (
    layout === 'concentric-gravity' ||
    layout === 'concentric-onion' ||
    layout === 'concentric-centrality' ||
    layout === 'concentric-backbone'
  );
}
