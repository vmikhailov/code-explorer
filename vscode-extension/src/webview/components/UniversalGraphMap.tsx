import React, { useEffect, useRef, useState, useMemo, useCallback } from 'react';
import cytoscape, { Core, EventObject } from 'cytoscape';
import dagre from 'cytoscape-dagre';
import { GraphData, GraphNode } from '../../../../proto/types';
import { attachNormalizedCytoscapeWheel } from '../utils/wheelZoom';
import {
  computeConcentricLayout,
  computeConcentricOrbitFit,
  computeAutoLayoutSizing,
  ConcentricOrbitGuide,
  ConcentricLayoutResult,
} from '../layout/concentricLayout';
import {
  OrbitConfig,
  sanitizeOrbitConfig,
  effectiveOrbitTier,
  orbitOrder,
  orbitTitle,
  compactSparseOrbits,
  DEFAULT_SPARSE_ORBIT_MERGE_THRESHOLD,
} from '../layout/orbitConfig';
import { computeConcentricEquispacedLayout } from '../layout/concentricEquispacedLayout';
import {
  computeConcentricGravityLayout,
  computeConcentricOnionLayout,
  computeConcentricCentralityLayout,
  computeConcentricBackboneLayout,
} from '../layout/concentricExperimentalLayouts';
import {
  CONCENTRIC_ALGORITHM_OPTIONS,
  isSelfLayeredConcentric,
} from '../layout/layoutCatalog';
import { LayoutSelectorPair } from './LayoutSelectorPair';
import { computeConcentricBarycentricLayout } from '../layout/projectMapLayout';
import { computeConcentricPolarForceLayout } from '../layout/concentricPolarForceLayout';
import { computeSwimlanesLayout, SwimlaneGuide, TierDefinition } from '../layout/swimlanesLayout';
import {
  DomainMermaidView,
  DomainMermaidHandle,
  MermaidDirection,
} from '../domain/components/DomainMermaidView';
import {
  CopyIcon,
  CheckIcon,
  MaximizeFitIcon,
  RefreshCwIcon,
  GroupGridIcon,
  ArrowDownIcon,
  ArrowRightIcon,
  CodeBracesIcon,
} from './Icons';
import { UniversalGraph3DCanvas } from './UniversalGraph3DCanvas';
import { getVsCodeApi } from '../vscodeApi';
import {
  SelectedNodeDetail,
  SelectedEdgeDetail,
  ConnectionDetailItem,
  EntityKind,
  CustomNodeGroup,
  CustomNodeGroupInput,
  SmartGroupRule,
  NodeContentMode,
  NodeSizingMode,
  NodeLabelMode,
  EdgeCurveMode,
  DomainLayoutName,
  GraphCyNodeDefinition,
  GraphCyEdgeDefinition,
} from '../domain/types';
import { getNodeBadgeSvgDataUri, getEntityBadgeMeta, resolveEntityKind } from '../domain/entityBadges';
import { matchesSearchTokens } from '../domain/searchUtils';
import { resolveGroupMemberIds } from '../domain/smartGrouping';
import {
  OrbitLegendItem,
  GROUP_NODE_SIZE,
  buildAllOrbitLegendItems,
  applyEdgeCurveMode,
  applyEdgeLabelVisibility,
  applyNodeLabelMode,
} from './DomainArchitectureView';
import { RawEdgeInfo } from '../domain/inspectorSchema';
import {
  DEFAULT_GRAPH_MAX_NODES,
  GraphScopeOption,
  evaluateGraphSizeGuard,
  useGraphLimits,
} from '../utils/graphLimits';
import { GraphTooLargeGuard } from './GraphTooLargeGuard';

const universalSessionMemory = new Map<string, string>();

const CATEGORY_PLURAL_LABELS: Record<string, string> = {
  Service: 'Services',
  Worker: 'Workers',
  TestSuite: 'Tests',
  Database: 'Databases',
  Table: 'Tables',
  Procedure: 'Procedures',
  Topic: 'Topics',
  ExternalService: 'External',
  CloudService: 'Cloud Services',
  App: 'Apps',
  CliTool: 'CLI Tools',
  Library: 'Libraries',
  Endpoint: 'Endpoints',
  EntryPoint: 'EntryPoints',
  Type: 'Classes',
  Interface: 'Interfaces',
  Enum: 'Enums',
  Struct: 'Structs',
  Function: 'Functions',
  Module: 'Modules',
  Folder: 'Folders',
  File: 'Files',
  Cloud: 'Cloud',
  CloudResource: 'Cloud Resources',
  DbSchema: 'Schemas',
  Query: 'Queries',
  Cache: 'Caches',
};

try {
  cytoscape.use(dagre);
} catch {
  // Already registered
}

export interface InspectorPresetDefinition {
  id: string;
  label: string;
  description?: string;
  icon?: string;
  isActive: boolean;
  onToggle: () => void;
  badge?: string | number;
}

export interface InspectorOverviewMetric {
  label: string;
  value: string | number;
  color?: string;
  highlight?: boolean;
}

export interface InspectorOverviewModel {
  title: string;
  subtitle?: string;
  icon?: string;
  metrics: InspectorOverviewMetric[];
  actionBanner?: {
    text: string;
    actionLabel: string;
    isActive: boolean;
    presetId?: string;
    onAction: () => void;
  };
}

export interface UniversalGraphMapProps {
  graph: GraphData | null;
  serverHttpUrl?: string;
  loading?: boolean;
  error?: string | null;

  hudLabel: string;
  hudTitle: string;
  headerControlsSlot?: React.ReactNode;

  tierDefinitions?: TierDefinition[];
  allowedLayouts?: Array<{ id: DomainLayoutName; label: string }>;
  defaultLayoutName?: DomainLayoutName;
  defaultOrbitConfig?: OrbitConfig;
  defaultNodeSizingMode?: NodeSizingMode;
  defaultNodeContentMode?: NodeContentMode;

  storagePrefix: string;

  inspectorOverviewSlot?: InspectorOverviewModel;
  visibilityPresetsSlot?: InspectorPresetDefinition[];

  onOpenFile?: (filePath: string, lineStart?: number) => void;
  onSelectNode?: (node: GraphNode | null) => void;
  onRefresh?: () => void;
  scopeOptions?: GraphScopeOption[];
  scopeLabel?: string;
  onSelectScope?: (scopeName: string) => void;
  onOpenNodeGrid?: () => void;
  onForceLoad?: () => void;
  onTypeFiltersChange?: (filters: { hiddenTypes: string[]; groupedTypes: string[] }) => void;
}

const DEFAULT_ALLOWED_LAYOUTS: Array<{ id: DomainLayoutName; label: string }> = [
  ...CONCENTRIC_ALGORITHM_OPTIONS.filter((o) => o.id !== 'concentric-sectors').map((o) => ({
    id: o.id,
    label: o.label,
  })),
  { id: 'orbital-3d', label: '3D Orbital' },
  { id: 'swimlanes', label: 'Swimlanes' },
  { id: 'dagre', label: 'Dagre (Hierarchy)' },
  { id: 'cose', label: 'CoSE (Force-Directed)' },
  { id: 'mermaid', label: 'Mermaid' },
];

const DEFAULT_SEVEN_TIER_ORBIT_CONFIG: OrbitConfig = {
  version: 1,
  orbits: [[0], [1], [2], [3], [4], [5], [6], [7], [8], [9]],
  kindTiers: {},
};

const KEY_GROUPED_TYPES = 'grouped_types';
const KEY_CUSTOM_GROUPS = 'custom_groups';
const EMPTY_STR = '';
const CLS_MULTI_SELECTED = 'multi-selected';
const CLS_HIGHLIGHTED_DIMMED = 'highlighted dimmed';
const EVT_CXTTAP = 'cxttap';
const SEL_NODE = 'node';
const GROUP_PREFIX = 'group:';
const CUSTOM_GROUP_PREFIX = 'group:custom:';
const KIND_GROUP_PREFIX = 'group:kind:';
const COLON_CHAR = ':';
const ELLIPSIS_SUFFIX = '...';
const CHECK_PREFIX = '✓ ';
const SPACE_STR = ' ';
const KEY_ENTER = 'Enter';
const RADIX_36 = 36;
const CUSTOM_GROUP_ID_PREFIX = 'cg_';
const UNDERSCORE_STR = '_';

const CYTOSCAPE_STYLES: cytoscape.StylesheetStyle[] = [
  {
    selector: 'node',
    style: {
      'shape': (ele: cytoscape.NodeSingular) => (ele.data('shape') as cytoscape.Css.NodeShape) || 'ellipse',
      'width': 'data(size)',
      'height': 'data(size)',
      'background-color': 'data(bgColor)',
      'background-image': 'data(badgeSvg)',
      'background-fit': 'contain',
      'background-clip': 'node',
      'background-width': '100%',
      'background-height': '100%',
      'border-width': 1.5,
      'border-color': 'data(borderColor)',
      'border-opacity': 0.65,
      'label': 'data(displayLabel)',
      'color': '#e2e8f0',
      'font-size': '16px',
      'font-weight': 400,
      'font-family': 'system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif',
      'text-valign': 'bottom',
      'text-halign': 'center',
      'text-margin-y': 7,
      'text-wrap': 'wrap',
      'text-max-width': '195px',
      'text-background-color': '#0d1320',
      'text-background-opacity': 0.8,
      'text-background-padding': '3px',
      'text-background-shape': 'roundrectangle',
      'text-border-width': 0,
      'transition-property': 'background-color, border-color, width, height, opacity',
      'transition-duration': 0.2,
    },
  },
  {
    selector: 'node[shape = "round-hexagon"]',
    style: {
      'width': (ele: cytoscape.NodeSingular) => Math.round(Number(ele.data('size') || 64) * (2 / Math.sqrt(3))),
      'height': 'data(size)',
    },
  },
  {
    selector: 'node.group-node',
    style: {
      'width': (ele: cytoscape.NodeSingular) => Math.round(Number(ele.data('size') || 68) * (2 / Math.sqrt(3))),
      'height': 'data(size)',
      'border-width': 1.8,
      'border-style': 'solid',
      'border-color': 'rgba(255, 255, 255, 0.3)',
      'border-opacity': 0.85,
      'underlay-opacity': 0,
      'font-weight': 500,
      'text-border-width': 0,
    },
  },
  {
    selector: 'node.multi-selected',
    style: {
      'border-color': '#38bdf8',
      'border-width': 4.5,
      'underlay-color': '#38bdf8',
      'underlay-padding': '8px',
      'underlay-opacity': 0.65,
    },
  },
  {
    selector: 'node:selected',
    style: {
      'border-color': '#ffffff',
      'border-width': 4,
      'underlay-color': '#38bdf8',
      'underlay-padding': '8px',
      'underlay-opacity': 0.5,
    },
  },
  {
    selector: 'node.hovered',
    style: {
      'border-color': '#38bdf8',
      'border-width': 4,
    },
  },
  {
    selector: 'node.label-hidden',
    style: {
      'text-opacity': 0,
    },
  },
  {
    selector: 'node.label-hover-only',
    style: {
      'text-opacity': 0,
    },
  },
  {
    selector: 'node.label-hover-only.hovered, node.label-hover-only:selected',
    style: {
      'text-opacity': 1,
      'z-index': 999,
    },
  },
  {
    selector: 'edge',
    style: {
      'width': 1.5,
      'line-color': '#64748b',
      'target-arrow-color': '#64748b',
      'target-arrow-shape': 'triangle',
      'arrow-scale': 1.5,
      'curve-style': 'bezier',
      'label': 'data(label)',
      'font-size': '13px',
      'font-weight': 500,
      'color': '#e2e8f0',
      'text-rotation': 'autorotate',
      'text-background-color': '#0d1320',
      'text-background-opacity': 0.92,
      'text-background-padding': '2.5px',
      'text-background-shape': 'roundrectangle',
      'text-border-width': 0,
      'opacity': 0.8,
    },
  },
  {
    selector: 'edge[category = "service_call"]',
    style: {
      'line-style': 'solid',
      'line-color': '#38bdf8',
      'target-arrow-color': '#38bdf8',
      'source-arrow-color': '#38bdf8',
    },
  },
  {
    selector: 'edge[category = "database"]',
    style: {
      'line-style': 'solid',
      'line-color': '#c084fc',
      'target-arrow-color': '#c084fc',
      'source-arrow-color': '#c084fc',
    },
  },
  {
    selector: 'edge[category = "messaging"]',
    style: {
      'line-style': 'dashed',
      'line-dash-pattern': [6, 4],
      'line-color': '#fbbf24',
      'target-arrow-color': '#fbbf24',
      'source-arrow-color': '#fbbf24',
    },
  },
  {
    selector: 'edge[category = "external"]',
    style: {
      'line-style': 'solid',
      'line-color': '#26a69a',
      'target-arrow-color': '#26a69a',
      'source-arrow-color': '#26a69a',
    },
  },
  {
    selector: 'edge[category = "library"]',
    style: {
      'line-style': 'solid',
      'line-color': '#34d399',
      'target-arrow-color': '#34d399',
      'source-arrow-color': '#34d399',
    },
  },
  {
    selector: 'edge[wiringOnly = "true"]',
    style: {
      'line-style': 'dashed',
      'line-dash-pattern': [5, 5],
      'opacity': 0.42,
    },
  },
  {
    selector: 'edge[hasCallWeight = "true"]',
    style: {
      'width': 'data(weight)',
      'arrow-scale': (ele: cytoscape.EdgeSingular) => Number(ele.data('arrowScale') ?? 1.2),
      'line-color': '#38bdf8',
      'target-arrow-color': '#38bdf8',
      'source-arrow-color': '#38bdf8',
    },
  },
  {
    selector: 'edge[isBidirectional = "true"]',
    style: {
      'source-arrow-shape': 'triangle',
      'target-arrow-shape': 'triangle',
      'source-arrow-fill': 'filled',
      'target-arrow-fill': 'filled',
    },
  },
  {
    selector: 'edge.highlighted, edge:selected, edge.hovered',
    style: {
      'width': 2.6,
      'opacity': 1,
      'z-index': 999,
      'arrow-scale': 1.6,
    },
  },
  {
    selector: 'edge.label-hover-only',
    style: {
      'label': '',
    },
  },
  {
    selector: 'edge.label-hover-only.hovered, edge.label-hover-only:selected, edge.label-hover-only.highlighted',
    style: {
      'label': 'data(label)',
    },
  },
  {
    selector: '.dimmed',
    style: {
      'opacity': 0.12,
    },
  },
  {
    selector: 'node.search-match',
    style: {
      'underlay-color': '#f59e0b',
      'underlay-padding': '12px',
      'underlay-opacity': 0.7,
      'border-color': '#fbbf24',
      'border-width': 4,
      'opacity': 1,
      'z-index': 999,
    },
  },
];

function classifyEdgeCategory(
  kind: string | undefined,
  targetKind: string | undefined
): 'service_call' | 'database' | 'messaging' | 'external' | 'library' | 'test' {
  const k = (kind || '').toLowerCase();
  const tk = (targetKind || '').toLowerCase();
  if (tk === 'database' || tk === 'table' || tk === 'procedure' || k.includes('db') || k.includes('sql') || k.includes('table')) {
    return 'database';
  }
  if (tk === 'topic' || k.includes('publish') || k.includes('subscribe') || k.includes('consume') || k.includes('topic') || k.includes('event')) {
    return 'messaging';
  }
  if (tk === 'externalservice' || tk === 'cloudservice' || tk === 'cloud' || tk === 'cloudresource') {
    return 'external';
  }
  if (tk === 'library') {
    return 'library';
  }
  return 'service_call';
}

export interface ParsedUniversalGraph {
  detailMap: Map<string, SelectedNodeDetail>;
  echelonMap: Map<string, number>;
  rawEdges: RawEdgeInfo[];
  allCyNodes: GraphCyNodeDefinition[];
  outAdj: Map<string, string[]>;
}

export function parseUniversalGraph(
  graph: GraphData | null,
  customTitlesByTier: Record<number, string> = {}
): ParsedUniversalGraph {
  const detailMap = new Map<string, SelectedNodeDetail>();
  const echelonMap = new Map<string, number>();
  const rawEdges: RawEdgeInfo[] = [];
  const allCyNodes: GraphCyNodeDefinition[] = [];
  const outAdj = new Map<string, string[]>();

  const nodes = graph?.nodes ?? [];
  const edges = graph?.edges ?? [];

  for (const n of nodes) {
    const p = n.properties ?? {};
    const rawKind = String(n.kind || 'Type');
    const kind: EntityKind = resolveEntityKind(rawKind, p);
    const badgeMeta = getEntityBadgeMeta(kind);
    const tier = Number.isFinite(Number(p.tier))
      ? Number(p.tier)
      : Number.isFinite(Number(p.echelon_tier))
      ? Number(p.echelon_tier)
      : 2;
    echelonMap.set(n.id, tier);

    let filesList: Array<{ id: string; name: string; filePath: string; lineStart: number }> = [];
    if (p.files) {
      try {
        const parsed = JSON.parse(p.files);
        if (Array.isArray(parsed)) {
          filesList = parsed.map((f: string, idx: number) => ({
            id: `${n.id}:file:${idx}`,
            name: String(f).split(/[/\\]/).pop() || String(f),
            filePath: String(f),
            lineStart: 1,
          }));
        }
      } catch {
        // ignored: files property is not a JSON array
      }
    }

    const primaryFilePath =
      n.filePath || p.file_path || p.path || (filesList.length > 0 ? filesList[0].filePath : undefined);
    const primaryLineStart = n.lineStart || (p.start_line ? parseInt(p.start_line, 10) : undefined);

    const isServerGroup = p.is_group === 'true';
    const detail: SelectedNodeDetail = {
      id: n.id,
      name: n.name || n.id,
      displayName: n.displayName || n.name || n.id,
      kind,
      isGroup: isServerGroup ? true : undefined,
      groupType: isServerGroup ? 'category' : undefined,
      groupKind: isServerGroup ? kind : undefined,
      displayTag: p.sub_kind || badgeMeta.code,
      bgColor: badgeMeta.kind === 'Unknown' ? p.color || p.bgColor || badgeMeta.bgColor : badgeMeta.bgColor,
      borderColor: badgeMeta.kind === 'Unknown' ? p.borderColor || badgeMeta.borderColor : badgeMeta.borderColor,
      primaryFilePath,
      primaryLineStart,
      properties: p,
      tier,
      tierLabel: p.tier_label || customTitlesByTier[tier] || `Tier ${tier}`,
      tierReason: p.tier_reason,
      inboundCallsCount: Number(p.fan_in || 0),
      outboundCallsCount: Number(p.fan_out || 0),
      dbCount: Number(p.data_file_count || 0),
      messagingCount: 0,
      fileCount: Number(p.file_count || filesList.length || 1),
      projects: filesList,
    };
    detailMap.set(n.id, detail);

    allCyNodes.push({
      group: 'nodes',
      data: {
        id: n.id,
        kind,
        echelonTier: tier,
      },
    });
  }

  // Compute accurate inbound/outbound/db/messaging counts from edges
  const inCounts = new Map<string, number>();
  const outCounts = new Map<string, number>();
  const dbCounts = new Map<string, number>();
  const msgCounts = new Map<string, number>();

  for (const e of edges) {
    const sDetail = detailMap.get(e.source);
    const tDetail = detailMap.get(e.target);
    if (!sDetail || !tDetail) continue;

    const count = Number(e.properties?.call_count ?? e.properties?.count ?? 1) || 1;
    const category = classifyEdgeCategory(e.kind, tDetail.kind);
    const edgeId = e.id ?? `${e.source}->${e.target}`;

    rawEdges.push({
      id: edgeId,
      source: e.source,
      target: e.target,
      category,
      label: e.properties?.label || e.kind || 'CALLS',
      count,
      kind: e.kind,
      wiringOnly: e.properties?.wiring_only === 'true',
      callWeightScaled: e.properties?.call_weight_scaled === 'true',
    });

    if (e.source !== e.target) {
      let targets = outAdj.get(e.source);
      if (!targets) {
        targets = [];
        outAdj.set(e.source, targets);
      }
      targets.push(e.target);
    }

    if (category === 'database') {
      dbCounts.set(e.source, (dbCounts.get(e.source) ?? 0) + 1);
      dbCounts.set(e.target, (dbCounts.get(e.target) ?? 0) + 1);
    } else if (category === 'messaging') {
      msgCounts.set(e.source, (msgCounts.get(e.source) ?? 0) + 1);
      msgCounts.set(e.target, (msgCounts.get(e.target) ?? 0) + 1);
    } else {
      outCounts.set(e.source, (outCounts.get(e.source) ?? 0) + count);
      inCounts.set(e.target, (inCounts.get(e.target) ?? 0) + count);
    }
  }

  for (const [id, detail] of detailMap.entries()) {
    if (inCounts.has(id)) detail.inboundCallsCount = inCounts.get(id)!;
    if (outCounts.has(id)) detail.outboundCallsCount = outCounts.get(id)!;
    if (dbCounts.has(id)) detail.dbCount = Math.max(detail.dbCount, dbCounts.get(id)!);
    if (msgCounts.has(id)) detail.messagingCount = msgCounts.get(id)!;
  }

  return { detailMap, echelonMap, rawEdges, allCyNodes, outAdj };
}

export interface ComputeUniversalVisibleGraphOptions {
  parsedGraph: ParsedUniversalGraph;
  hiddenNodeIds?: Set<string>;
  hiddenTypes?: Set<EntityKind>;
  hiddenOrbitTiers?: Set<number>;
  hideIsolatedNodes?: boolean;
  groupedTypes?: Set<EntityKind>;
  customGroups?: CustomNodeGroup[];
  orbitConfig?: OrbitConfig;
  customTitlesByTier?: Record<number, string>;
  baseIconSize?: number;
  nodeSizingMode?: NodeSizingMode;
  nodeContentMode?: NodeContentMode;
}

export function computeUniversalVisibleGraph(options: ComputeUniversalVisibleGraphOptions) {
  const {
    parsedGraph,
    hiddenNodeIds = new Set<string>(),
    hiddenTypes = new Set<EntityKind>(),
    hiddenOrbitTiers = new Set<number>(),
    hideIsolatedNodes = false,
    groupedTypes = new Set<EntityKind>(),
    customGroups = [],
    orbitConfig = DEFAULT_SEVEN_TIER_ORBIT_CONFIG,
    customTitlesByTier = {},
    baseIconSize = 48,
    nodeSizingMode = 'sqrt-weight',
    nodeContentMode = 'icon',
  } = options;

  const candidateNodeIds = new Set<string>();
  for (const [id, detail] of parsedGraph.detailMap.entries()) {
    if (hiddenNodeIds.has(id)) continue;
    if (hiddenTypes.has(detail.kind)) continue;
    const effTier = effectiveOrbitTier(orbitConfig, detail.kind, detail.tier ?? 2);
    if (hiddenOrbitTiers.has(effTier)) continue;
    candidateNodeIds.add(id);
  }

  const activeRawEdges = parsedGraph.rawEdges.filter(
    (e) => candidateNodeIds.has(e.source) && candidateNodeIds.has(e.target) && e.source !== e.target
  );

  if (hideIsolatedNodes) {
    const connected = new Set<string>();
    for (const e of activeRawEdges) {
      connected.add(e.source);
      connected.add(e.target);
    }
    for (const id of Array.from(candidateNodeIds)) {
      if (!connected.has(id)) {
        candidateNodeIds.delete(id);
      }
    }
  }

  const nodeToGroupId = new Map<string, string>();
  const synthesizedGroupNodes: SelectedNodeDetail[] = [];
  const synthesizedGroupCyNodes: GraphCyNodeDefinition[] = [];

  // 1. Custom & Smart Groups (precedence over category collapse)
  const candidateDetails: SelectedNodeDetail[] = [];
  for (const id of candidateNodeIds) {
    const d = parsedGraph.detailMap.get(id);
    if (d) candidateDetails.push(d);
  }

  for (const group of customGroups) {
    if (!group.collapsed) continue;
    const resolvedIds = resolveGroupMemberIds(
      group,
      candidateDetails,
      activeRawEdges,
      parsedGraph.echelonMap
    );
    const memberIds = resolvedIds.filter((id) => candidateNodeIds.has(id) && !nodeToGroupId.has(id));
    if (memberIds.length < 1) continue;

    const groupId = `group:custom:${group.id}`;
    if (hiddenNodeIds.has(groupId)) {
      for (const mId of memberIds) {
        candidateNodeIds.delete(mId);
      }
      continue;
    }
    for (const mId of memberIds) {
      nodeToGroupId.set(mId, groupId);
    }

    const memberNodes = memberIds
      .map((id) => parsedGraph.detailMap.get(id)!)
      .filter(Boolean);
    const memberTiers = memberNodes.map((m) =>
      effectiveOrbitTier(orbitConfig, m.kind, m.tier ?? parsedGraph.echelonMap.get(m.id) ?? 2)
    );
    const minTier = memberTiers.length > 0 ? Math.min(...memberTiers) : 2;

    const allSameKind = memberNodes.length > 0 && memberNodes.every((m) => m.kind === memberNodes[0].kind);
    const groupKind: EntityKind = allSameKind ? memberNodes[0].kind : 'Group';
    const badgeMeta = getEntityBadgeMeta(groupKind);
    const displayName = `${group.name} (${memberNodes.length})`;
    const badgeSvg = getNodeBadgeSvgDataUri(groupKind, { isGroup: true, count: memberNodes.length });

    const groupDetail: SelectedNodeDetail = {
      id: groupId,
      name: group.name,
      displayName,
      kind: groupKind,
      isGroup: true,
      groupType: 'custom',
      customGroupId: group.id,
      groupKind: allSameKind ? groupKind : undefined,
      memberIds,
      memberNodes,
      internalConnections: [],
      displayTag: allSameKind ? badgeMeta.code : 'GRP',
      bgColor: badgeMeta.bgColor,
      borderColor: badgeMeta.borderColor,
      tier: minTier,
      tierLabel: customTitlesByTier[minTier] || `Tier ${minTier}`,
      inboundCallsCount: 0,
      outboundCallsCount: 0,
      dbCount: 0,
      messagingCount: 0,
      fileCount: memberNodes.reduce((sum, m) => sum + (m.fileCount || 1), 0),
      projects: memberNodes.flatMap((m) => m.projects || []),
    };

    synthesizedGroupNodes.push(groupDetail);
    synthesizedGroupCyNodes.push({
      group: 'nodes',
      classes: 'group-node',
      data: {
        id: groupId,
        name: group.name,
        displayLabel: group.name,
        kind: groupKind,
        isGroup: 'true',
        groupType: 'custom',
        shape: 'round-hexagon',
        size: GROUP_NODE_SIZE,
        bgColor: badgeMeta.bgColor,
        borderColor: badgeMeta.borderColor,
        badgeSvg,
        echelonTier: minTier,
      },
    });
  }

  // 2. Category Groups (for kinds in groupedTypes)
  for (const kind of groupedTypes) {
    if (hiddenTypes.has(kind)) continue;
    const memberIds: string[] = [];
    for (const id of candidateNodeIds) {
      if (nodeToGroupId.has(id)) continue;
      const d = parsedGraph.detailMap.get(id);
      if (d?.isGroup) continue;
      if (d?.kind === kind) {
        memberIds.push(id);
      }
    }

    if (memberIds.length < 2) continue; // Only collapse if >= 2 visible nodes of this kind

    const groupId = `group:kind:${kind}`;
    for (const mId of memberIds) {
      nodeToGroupId.set(mId, groupId);
    }

    const memberNodes = memberIds
      .map((id) => parsedGraph.detailMap.get(id)!)
      .filter(Boolean);
    const memberTiers = memberNodes.map((m) =>
      effectiveOrbitTier(orbitConfig, m.kind, m.tier ?? parsedGraph.echelonMap.get(m.id) ?? 2)
    );
    const minTier = memberTiers.length > 0 ? Math.min(...memberTiers) : 2;

    const badgeMeta = getEntityBadgeMeta(kind);
    const pluralLabel = CATEGORY_PLURAL_LABELS[kind] || `${badgeMeta.label || kind}s`;
    const displayName = `${pluralLabel} (${memberNodes.length})`;
    const badgeSvg = getNodeBadgeSvgDataUri(kind, { isGroup: true, count: memberNodes.length });

    const groupDetail: SelectedNodeDetail = {
      id: groupId,
      name: pluralLabel,
      displayName,
      kind,
      isGroup: true,
      groupType: 'category',
      groupKind: kind,
      memberIds,
      memberNodes,
      internalConnections: [],
      displayTag: badgeMeta.code,
      bgColor: badgeMeta.bgColor,
      borderColor: badgeMeta.borderColor,
      tier: minTier,
      tierLabel: customTitlesByTier[minTier] || `Tier ${minTier}`,
      inboundCallsCount: 0,
      outboundCallsCount: 0,
      dbCount: 0,
      messagingCount: 0,
      fileCount: memberNodes.reduce((sum, m) => sum + (m.fileCount || 1), 0),
      projects: memberNodes.flatMap((m) => m.projects || []),
    };

    synthesizedGroupNodes.push(groupDetail);
    synthesizedGroupCyNodes.push({
      group: 'nodes',
      classes: 'group-node',
      data: {
        id: groupId,
        name: pluralLabel,
        displayLabel: pluralLabel,
        kind,
        isGroup: 'true',
        groupType: 'category',
        shape: 'round-hexagon',
        size: GROUP_NODE_SIZE,
        bgColor: badgeMeta.bgColor,
        borderColor: badgeMeta.borderColor,
        badgeSvg,
        echelonTier: minTier,
      },
    });
  }

  const effDetailMap = new Map<string, SelectedNodeDetail>(parsedGraph.detailMap);
  for (const g of synthesizedGroupNodes) {
    effDetailMap.set(g.id, g);
  }

  const vNodes: GraphCyNodeDefinition[] = [];
  for (const id of candidateNodeIds) {
    if (nodeToGroupId.has(id)) continue;
    const detail = parsedGraph.detailMap.get(id)!;
    const badgeMeta = getEntityBadgeMeta(detail.kind);
    const effTier = effectiveOrbitTier(orbitConfig, detail.kind, detail.tier ?? 2);
    const totalConnections =
      detail.inboundCallsCount + detail.outboundCallsCount + detail.dbCount + detail.messagingCount;
    const weightVal = Math.max(1, detail.fileCount || totalConnections || 1);

    let computedSize = baseIconSize;
    if (nodeSizingMode === 'sqrt-weight') {
      const base = Math.round(baseIconSize * (34 / 52));
      const factor = (baseIconSize / 52) * 8.5;
      const minSize = Math.round(baseIconSize * (36 / 52));
      const maxSize = Math.round(baseIconSize * (88 / 52));
      computedSize = Math.round(Math.max(minSize, Math.min(maxSize, base + factor * Math.sqrt(weightVal))));
    } else if (nodeSizingMode === 'degree') {
      const base = Math.round(baseIconSize * (36 / 52));
      const factor = (baseIconSize / 52) * 6.5;
      const minSize = Math.round(baseIconSize * (38 / 52));
      const maxSize = Math.round(baseIconSize * (88 / 52));
      computedSize = Math.round(
        Math.max(minSize, Math.min(maxSize, base + factor * Math.sqrt(Math.max(1, totalConnections))))
      );
    }

    const isServerGroup = Boolean(detail.isGroup);
    const serverMemberCount = Number(detail.properties?.member_count || 0) || 0;
    const metricText = detail.fileCount && detail.fileCount > 1 ? `${detail.fileCount}f` : `${totalConnections}`;
    const badgeSvg = getNodeBadgeSvgDataUri(detail.kind, {
      isGroup: isServerGroup,
      count: serverMemberCount,
      contentMode: nodeContentMode,
      metricText,
    });

    vNodes.push({
      group: 'nodes',
      classes: isServerGroup ? 'group-node' : undefined,
      data: {
        id,
        displayLabel: detail.displayName,
        name: detail.name,
        kind: detail.kind,
        isGroup: isServerGroup ? 'true' : undefined,
        groupType: isServerGroup ? 'category' : undefined,
        echelonTier: effTier,
        shape: isServerGroup ? 'round-hexagon' : badgeMeta.shape,
        size: isServerGroup ? GROUP_NODE_SIZE : computedSize,
        bgColor: detail.bgColor,
        borderColor: detail.borderColor,
        badgeSvg,
      },
    });
  }
  vNodes.push(...synthesizedGroupCyNodes);

  const visibleNodeIds = new Set<string>(vNodes.map((n) => n.data.id as string));

  interface MappedInteraction {
    id: string;
    source: string;
    target: string;
    originalSourceId: string;
    originalSourceName: string;
    originalTargetId: string;
    originalTargetName: string;
    category: 'service_call' | 'database' | 'messaging' | 'external' | 'library' | 'test' | 'deployment';
    label: string;
    count: number;
    kind?: string;
    wiringOnly?: boolean;
    callWeightScaled?: boolean;
  }

  // Bundle parallel edges per effective pair {effU, effV} and record intra-group connections
  const pairMap = new Map<string, MappedInteraction[]>();
  const effRawEdges: RawEdgeInfo[] = [];

  for (const e of activeRawEdges) {
    if (!candidateNodeIds.has(e.source) || !candidateNodeIds.has(e.target)) continue;
    const effU = nodeToGroupId.get(e.source) ?? e.source;
    const effV = nodeToGroupId.get(e.target) ?? e.target;

    if (effU === effV && e.source !== e.target) {
      const gDetail = effDetailMap.get(effU);
      if (gDetail && gDetail.internalConnections) {
        gDetail.internalConnections.push({
          id: `${effU}:int:${e.source}->${e.target}:${e.category}:${e.kind || e.label}`,
          sourceId: e.source,
          sourceName: parsedGraph.detailMap.get(e.source)?.displayName || e.source,
          targetId: e.target,
          targetName: parsedGraph.detailMap.get(e.target)?.displayName || e.target,
          category: e.category,
          kind: e.kind || e.label || 'CALLS',
          label: e.label,
          count: e.count,
          isTransitive: false,
        });
      }
    } else if (effU !== effV && visibleNodeIds.has(effU) && visibleNodeIds.has(effV)) {
      const key = effU < effV ? `${effU}--${effV}` : `${effV}--${effU}`;
      let list = pairMap.get(key);
      if (!list) {
        list = [];
        pairMap.set(key, list);
      }
      list.push({
        id: e.id,
        source: effU,
        target: effV,
        originalSourceId: e.source,
        originalSourceName: parsedGraph.detailMap.get(e.source)?.displayName || e.source,
        originalTargetId: e.target,
        originalTargetName: parsedGraph.detailMap.get(e.target)?.displayName || e.target,
        category: e.category,
        label: e.label,
        count: e.count,
        kind: e.kind,
        wiringOnly: e.wiringOnly,
        callWeightScaled: e.callWeightScaled,
      });

      effRawEdges.push({
        id: e.id,
        source: effU,
        target: effV,
        category: e.category,
        label: e.label,
        count: e.count,
        kind: e.kind,
        wiringOnly: e.wiringOnly,
        callWeightScaled: e.callWeightScaled,
      });
    }
  }

  const vEdges: GraphCyEdgeDefinition[] = [];
  const eDetailMap = new Map<string, SelectedEdgeDetail>();

  for (const [pairKey, items] of pairMap.entries()) {
    if (items.length === 0) continue;
    const nodeU = items[0].source < items[0].target ? items[0].source : items[0].target;
    const nodeV = items[0].source < items[0].target ? items[0].target : items[0].source;
    const hasUtoV = items.some((i) => i.source === nodeU && i.target === nodeV);
    const hasVtoU = items.some((i) => i.source === nodeV && i.target === nodeU);
    const isBidirectional = hasUtoV && hasVtoU;

    const edgeSource = hasUtoV ? nodeU : nodeV;
    const edgeTarget = hasUtoV ? nodeV : nodeU;
    const primaryCategory =
      items[0].category === 'library' || items[0].category === 'test' ? 'service_call' : items[0].category;
    const totalCount = items.reduce((sum, i) => sum + i.count, 0);
    const directCallsCount = items
      .filter((i) => i.category === 'service_call' || i.category === 'library')
      .reduce((s, i) => s + i.count, 0);
    const messagingCount = items.filter((i) => i.category === 'messaging').reduce((s, i) => s + i.count, 0);
    const dbCount = items.filter((i) => i.category === 'database').reduce((s, i) => s + i.count, 0);

    const edgeLabel = isBidirectional
      ? `⇄ ${totalCount}`
      : primaryCategory === 'database'
      ? 'USES_DB'
      : totalCount > 1
      ? `${totalCount} calls`
      : items[0].label || 'CALLS';

    const isWiringOnly = items.every((i) => i.wiringOnly);
    const hasCallWeight = items.some((i) => i.callWeightScaled);
    const scaledWeight = hasCallWeight
      ? Number(Math.min(2.8, Math.max(1.2, 1.0 + Math.log2(totalCount + 1) * 0.24)).toFixed(2))
      : 1.5;
    const scaledArrow = hasCallWeight
      ? Number(Math.max(0.95, Math.min(1.45, 2.2 / scaledWeight)).toFixed(2))
      : 1.5;

    const edgeId = `edge:${pairKey}`;
    vEdges.push({
      group: 'edges',
      data: {
        id: edgeId,
        source: edgeSource,
        target: edgeTarget,
        category: items[0].category,
        label: edgeLabel,
        count: totalCount,
        weight: scaledWeight,
        arrowScale: scaledArrow,
        hasCallWeight: hasCallWeight ? 'true' : 'false',
        wiringOnly: isWiringOnly ? 'true' : 'false',
        isBidirectional: isBidirectional ? 'true' : 'false',
      },
    });

    const sDetail = effDetailMap.get(edgeSource);
    const tDetail = effDetailMap.get(edgeTarget);
    const detailItems: ConnectionDetailItem[] = items.map((it) => ({
      id: it.id,
      sourceId: it.originalSourceId,
      sourceName: it.originalSourceName,
      targetId: it.originalTargetId,
      targetName: it.originalTargetName,
      category: it.category,
      kind: it.kind || it.label,
      label: it.label,
      count: it.count,
      isTransitive: false,
    }));

    eDetailMap.set(edgeId, {
      id: edgeId,
      sourceId: edgeSource,
      sourceName: sDetail?.displayName || edgeSource,
      sourceKind: sDetail?.kind || 'Type',
      sourceTag: sDetail?.displayTag || 'TYP',
      sourceBgColor: sDetail?.bgColor || '#3b82f6',
      targetId: edgeTarget,
      targetName: tDetail?.displayName || edgeTarget,
      targetKind: tDetail?.kind || 'Type',
      targetTag: tDetail?.displayTag || 'TYP',
      targetBgColor: tDetail?.bgColor || '#3b82f6',
      isBidirectional,
      hasForward: hasUtoV,
      hasReverse: hasVtoU,
      totalInteractions: totalCount,
      directCallsCount,
      messagingCount,
      transitiveCount: 0,
      dbCount,
      primaryCategory,
      items: detailItems,
    });

    if (sDetail?.isGroup) {
      sDetail.outboundCallsCount +=
        directCallsCount + items.filter((i) => i.category === 'external').reduce((s, i) => s + i.count, 0);
      sDetail.dbCount += dbCount;
      sDetail.messagingCount += messagingCount;
    }
    if (tDetail?.isGroup) {
      tDetail.inboundCallsCount +=
        directCallsCount + items.filter((i) => i.category === 'external').reduce((s, i) => s + i.count, 0);
      tDetail.dbCount += dbCount;
      tDetail.messagingCount += messagingCount;
    }
  }

  return {
    visibleNodes: vNodes,
    visibleEdges: vEdges,
    edgeDetailMap: eDetailMap,
    effectiveRawEdges: effRawEdges,
    effectiveDetailMap: effDetailMap,
  };
}

interface UniversalGraphSwimlaneGuidesProps {
  swimlaneGuides: SwimlaneGuide[];
  zoom: number;
}

const UniversalGraphSwimlaneGuides: React.FC<UniversalGraphSwimlaneGuidesProps> = ({
  swimlaneGuides,
  zoom,
}) => {
  return (
    <>
      {swimlaneGuides.map((g) => {
        const strokeW = Math.max(1, Math.min(3, 1.5 / zoom));
        const dashPattern = `${Math.round(6 / zoom)} ${Math.round(4 / zoom)}`;
        const zoomFactor = Math.max(0.75, Math.min(1.35, 1 / zoom));
        const headerHeight = Math.max(24, Math.min(36, 28 * zoomFactor));
        const hPad = Math.max(6, Math.min(12, 8 * zoomFactor));
        const boxWidth = Math.max(40, g.width - hPad * 2);
        const maxTextWidth = Math.max(20, boxWidth - 14);

        const fullLabel = `${g.icon ? g.icon + SPACE_STR : EMPTY_STR}${g.title} (${g.count})`;
        const estCharWidth = 0.56;
        const preferredFontSize = 11.5 * zoomFactor;
        const maxFittingFontSize = maxTextWidth / (fullLabel.length * estCharWidth);
        const finalFontSize = Math.min(preferredFontSize, Math.max(8, maxFittingFontSize));

        let displayLabel = fullLabel;
        if (fullLabel.length * 8 * estCharWidth > maxTextWidth) {
          const iconPart = g.icon ? g.icon + SPACE_STR : EMPTY_STR;
          const countPart = ` (${g.count})`;
          const fixedLen = iconPart.length + countPart.length + 3;
          const availableTitleChars = Math.max(
            3,
            Math.floor(maxTextWidth / (8 * estCharWidth) - fixedLen)
          );
          const truncatedTitle =
            g.title.length > availableTitleChars
              ? g.title.substring(0, availableTitleChars).trim() + ELLIPSIS_SUFFIX
              : g.title;
          displayLabel = `${iconPart}${truncatedTitle}${countPart}`;
        }

        const isSqueezed = fullLabel.length * finalFontSize * estCharWidth > maxTextWidth;

        return (
          <g key={g.id}>
            <rect
              x={g.x}
              y={g.y}
              width={g.width}
              height={g.height}
              rx={Math.min(12, 8 * zoomFactor)}
              fill="rgba(15, 23, 42, 0.45)"
              stroke={`${g.color}35`}
              strokeWidth={strokeW}
              strokeDasharray={dashPattern}
            />
            <rect
              x={g.x + hPad}
              y={g.y + hPad}
              width={boxWidth}
              height={headerHeight}
              rx={Math.min(6, 4 * zoomFactor)}
              fill="rgba(15, 23, 42, 0.92)"
              stroke={`${g.color}70`}
              strokeWidth={strokeW}
            />
            <text
              x={g.x + g.width / 2}
              y={g.y + hPad + headerHeight / 2}
              fill={g.color}
              fontSize={`${finalFontSize}px`}
              fontWeight="700"
              textAnchor="middle"
              dominantBaseline="central"
              textLength={isSqueezed ? maxTextWidth : undefined}
              lengthAdjust={isSqueezed ? 'spacingAndGlyphs' : undefined}
            >
              <title>{fullLabel}</title>
              {displayLabel}
            </text>
          </g>
        );
      })}
    </>
  );
};

interface UniversalGraphContextMenuState {
  x: number;
  y: number;
  nodeId: string;
  nodeName: string;
  nodeKind: EntityKind;
}

interface UniversalGraphGroupingOverlaysProps {
  multiSelectedNodeIds: Set<string>;
  floatingGroupName: string;
  setFloatingGroupName: React.Dispatch<React.SetStateAction<string>>;
  createCustomGroup: (name: string, nodeIds: string[]) => void;
  clearMultiSelection: () => void;
  contextMenu: UniversalGraphContextMenuState | null;
  setContextMenu: React.Dispatch<React.SetStateAction<UniversalGraphContextMenuState | null>>;
  isAddGroupSubmenuOpen: boolean;
  setIsAddGroupSubmenuOpen: React.Dispatch<React.SetStateAction<boolean>>;
  customGroups: CustomNodeGroup[];
  addNodesToCustomGroup: (groupId: string, nodeIds: string[]) => void;
  deleteCustomGroup: (groupId: string) => void;
  toggleTypeGrouping: (kind: EntityKind) => void;
  setSelectedNodeId: React.Dispatch<React.SetStateAction<string | null>>;
  getDownstreamNodeIds: (rootNodeId: string) => string[];
  hideNode: (nodeId: string) => void;
  hideDownstreamNodes: (rootNodeId: string) => void;
  hideAllOfKind: (kind: EntityKind) => void;
}

const UniversalGraphGroupingOverlays: React.FC<UniversalGraphGroupingOverlaysProps> = ({
  multiSelectedNodeIds,
  floatingGroupName,
  setFloatingGroupName,
  createCustomGroup,
  clearMultiSelection,
  contextMenu,
  setContextMenu,
  isAddGroupSubmenuOpen,
  setIsAddGroupSubmenuOpen,
  customGroups,
  addNodesToCustomGroup,
  deleteCustomGroup,
  toggleTypeGrouping,
  setSelectedNodeId,
  getDownstreamNodeIds,
  hideNode,
  hideDownstreamNodes,
  hideAllOfKind,
}) => {
  return (
    <>
      {multiSelectedNodeIds.size > 0 && (
        <div
          className="canvas-multiselect-bar"
          style={{
            position: 'absolute',
            bottom: 24,
            left: '50%',
            transform: 'translateX(-50%)',
            zIndex: 999,
            display: 'flex',
            alignItems: 'center',
            gap: 8,
            background: 'rgba(15, 23, 42, 0.92)',
            border: '1px solid rgba(56, 189, 248, 0.4)',
            borderRadius: 8,
            padding: '6px 12px',
            boxShadow: '0 8px 24px rgba(0, 0, 0, 0.45)',
            backdropFilter: 'blur(8px)',
          }}
        >
          <span style={{ fontSize: '12px', fontWeight: 600, color: '#38bdf8' }}>
            {multiSelectedNodeIds.size} selected
          </span>
          <input
            type="text"
            placeholder="Group name (optional)..."
            value={floatingGroupName}
            onChange={(e) => setFloatingGroupName(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === KEY_ENTER) {
                e.preventDefault();
                createCustomGroup(
                  floatingGroupName.trim() || `Group (${multiSelectedNodeIds.size})`,
                  Array.from(multiSelectedNodeIds)
                );
                setFloatingGroupName(EMPTY_STR);
              }
            }}
            style={{
              background: 'rgba(255, 255, 255, 0.08)',
              border: '1px solid rgba(255, 255, 255, 0.15)',
              borderRadius: 4,
              padding: '3px 8px',
              fontSize: '11px',
              color: '#f8fafc',
              outline: 'none',
              width: 150,
            }}
          />
          <button
            type="button"
            onClick={() => {
              createCustomGroup(
                floatingGroupName.trim() || `Group (${multiSelectedNodeIds.size})`,
                Array.from(multiSelectedNodeIds)
              );
              setFloatingGroupName(EMPTY_STR);
            }}
            style={{
              background: '#0284c7',
              color: '#ffffff',
              border: 'none',
              borderRadius: 4,
              padding: '4px 10px',
              fontSize: '11px',
              fontWeight: 600,
              cursor: 'pointer',
              display: 'flex',
              alignItems: 'center',
              gap: 4,
            }}
          >
            <span>Group</span>
          </button>
          <button
            type="button"
            onClick={clearMultiSelection}
            style={{
              background: 'transparent',
              border: '1px solid rgba(255, 255, 255, 0.2)',
              color: '#94a3b8',
              borderRadius: 4,
              padding: '4px 8px',
              fontSize: '11px',
              cursor: 'pointer',
            }}
            title="Clear multi-selection"
          >
            Clear
          </button>
        </div>
      )}

      {contextMenu &&
        (() => {
          const isGroupNode = contextMenu.nodeId.startsWith(GROUP_PREFIX);
          const targetNodeIds =
            multiSelectedNodeIds.has(contextMenu.nodeId) && multiSelectedNodeIds.size > 1
              ? Array.from(multiSelectedNodeIds)
              : [contextMenu.nodeId];
          const downstreamNodeIds = isGroupNode ? [] : getDownstreamNodeIds(contextMenu.nodeId);
          const isSubmenuLeft =
            typeof window !== 'undefined' && contextMenu.x + 360 > window.innerWidth;

          return (
            <div
              className="domain-node-context-menu"
              style={{
                position: 'absolute',
                left: `${contextMenu.x}px`,
                top: `${contextMenu.y}px`,
                zIndex: 1000,
              }}
              onClick={(e) => e.stopPropagation()}
            >
              <div className="context-menu-header">
                <span className="context-menu-title" title={contextMenu.nodeName}>
                  {contextMenu.nodeName}
                </span>
                <span className="context-menu-kind">{contextMenu.nodeKind}</span>
              </div>
              <div className="context-menu-divider" />
              {multiSelectedNodeIds.size > 1 && (
                <button
                  type="button"
                  className="context-menu-item"
                  onClick={() => {
                    createCustomGroup(
                      `Group (${multiSelectedNodeIds.size})`,
                      Array.from(multiSelectedNodeIds)
                    );
                    setContextMenu(null);
                  }}
                >
                  <span>Group {multiSelectedNodeIds.size} Selected</span>
                </button>
              )}
              {!isGroupNode && (
                <>
                  <div
                    className="context-menu-submenu-container"
                    onMouseEnter={() => setIsAddGroupSubmenuOpen(true)}
                    onMouseLeave={() => setIsAddGroupSubmenuOpen(false)}
                  >
                    <button
                      type="button"
                      className="context-menu-item context-menu-submenu-trigger"
                      onClick={(e) => {
                        e.stopPropagation();
                        setIsAddGroupSubmenuOpen((prev) => !prev);
                      }}
                    >
                      <span>Add to group</span>
                      <span className="submenu-arrow">▶</span>
                    </button>
                    {isAddGroupSubmenuOpen && (
                      <div className={`context-menu-submenu ${isSubmenuLeft ? 'submenu-left' : EMPTY_STR}`}>
                        {customGroups.map((group) => {
                          const isMember = targetNodeIds.every((id) => group.nodeIds.includes(id));
                          return (
                            <button
                              key={group.id}
                              type="button"
                              className="context-menu-item"
                              onClick={() => {
                                addNodesToCustomGroup(group.id, targetNodeIds);
                                setContextMenu(null);
                              }}
                            >
                              <span className="context-menu-submenu-item-name" title={group.name}>
                                {isMember ? CHECK_PREFIX : EMPTY_STR}
                                {group.name}
                              </span>
                              <span className="context-menu-badge">{group.nodeIds.length}</span>
                            </button>
                          );
                        })}
                        {customGroups.length > 0 && <div className="context-menu-divider" />}
                        <button
                          type="button"
                          className="context-menu-item"
                          onClick={() => {
                            const defaultName =
                              targetNodeIds.length > 1
                                ? `Group (${targetNodeIds.length})`
                                : `Group of ${contextMenu.nodeName}`;
                            createCustomGroup(defaultName, targetNodeIds);
                            setContextMenu(null);
                          }}
                        >
                          <span>+ New Group...</span>
                        </button>
                      </div>
                    )}
                  </div>
                  <button
                    type="button"
                    className="context-menu-item"
                    disabled={downstreamNodeIds.length === 0}
                    onClick={() => {
                      createCustomGroup(`Downstream of ${contextMenu.nodeName}`, downstreamNodeIds);
                      setContextMenu(null);
                    }}
                  >
                    <span>
                      Group all downstream{' '}
                      {downstreamNodeIds.length > 0 ? `(${downstreamNodeIds.length})` : EMPTY_STR}
                    </span>
                  </button>
                </>
              )}
              {isGroupNode && (
                <button
                  type="button"
                  className="context-menu-item"
                  onClick={() => {
                    const gId = contextMenu.nodeId;
                    if (gId.startsWith(CUSTOM_GROUP_PREFIX)) {
                      deleteCustomGroup(gId.replace(CUSTOM_GROUP_PREFIX, EMPTY_STR));
                    } else if (gId.startsWith(KIND_GROUP_PREFIX)) {
                      toggleTypeGrouping(gId.replace(KIND_GROUP_PREFIX, EMPTY_STR) as EntityKind);
                    }
                    setContextMenu(null);
                    setSelectedNodeId(null);
                  }}
                >
                  <span>Ungroup / Expand</span>
                </button>
              )}
              <div className="context-menu-divider" />
              <button
                type="button"
                className="context-menu-item"
                onClick={() => hideNode(contextMenu.nodeId)}
              >
                <span>Hide Node</span>
              </button>
              <button
                type="button"
                className="context-menu-item"
                onClick={() => hideDownstreamNodes(contextMenu.nodeId)}
              >
                <span>Hide Downstream</span>
              </button>
              {!isGroupNode && (
                <button
                  type="button"
                  className="context-menu-item"
                  onClick={() => {
                    toggleTypeGrouping(contextMenu.nodeKind);
                    setContextMenu(null);
                  }}
                >
                  <span>Group all {getEntityBadgeMeta(contextMenu.nodeKind).label}s</span>
                </button>
              )}
              <button
                type="button"
                className="context-menu-item"
                onClick={() => hideAllOfKind(contextMenu.nodeKind)}
              >
                <span>Hide all {getEntityBadgeMeta(contextMenu.nodeKind).label}s</span>
              </button>
            </div>
          );
        })()}
    </>
  );
};

export const UniversalGraphMap: React.FC<UniversalGraphMapProps> = ({
  graph,
  loading = false,
  error = null,
  hudLabel,
  hudTitle,
  headerControlsSlot,
  tierDefinitions,
  allowedLayouts = DEFAULT_ALLOWED_LAYOUTS,
  defaultLayoutName = 'concentric',
  defaultOrbitConfig = DEFAULT_SEVEN_TIER_ORBIT_CONFIG,
  defaultNodeSizingMode = 'sqrt-weight',
  defaultNodeContentMode = 'icon',
  storagePrefix,
  inspectorOverviewSlot,
  visibilityPresetsSlot,
  onOpenFile,
  onSelectNode,
  onRefresh,
  scopeOptions,
  scopeLabel,
  onSelectScope,
  onOpenNodeGrid,
  onForceLoad,
  onTypeFiltersChange,
}) => {
  const graphLimits = useGraphLimits();
  const [localForceRender, setLocalForceRender] = useState(false);

  useEffect(() => {
    setLocalForceRender(false);
  }, [graph]);
  const readStored = useCallback(
    (suffix: string, fallback: string): string => {
      const key = `${storagePrefix}${suffix}`;
      if (universalSessionMemory.has(key)) {
        return universalSessionMemory.get(key) ?? fallback;
      }
      try {
        const api = getVsCodeApi();
        const state = api?.getState();
        if (state?.domainSession && typeof state.domainSession[key] === 'string') {
          universalSessionMemory.set(key, state.domainSession[key]);
          return state.domainSession[key];
        }
      } catch {
        // ignored
      }
      try {
        if (typeof localStorage !== 'undefined') {
          const val = localStorage.getItem(key);
          if (val !== null) {
            universalSessionMemory.set(key, val);
            return val;
          }
        }
      } catch {
        // ignored: localStorage unavailable in restricted webview context
      }
      return fallback;
    },
    [storagePrefix]
  );

  const writeStored = useCallback(
    (suffix: string, val: string): void => {
      const key = `${storagePrefix}${suffix}`;
      universalSessionMemory.set(key, val);
      try {
        const api = getVsCodeApi();
        if (api) {
          const current = api.getState() || {};
          const domainSession = { ...(current.domainSession || {}), [key]: val };
          api.setState({ ...current, domainSession });
        }
      } catch {
        // ignored
      }
      try {
        if (typeof localStorage !== 'undefined') {
          localStorage.setItem(key, val);
        }
      } catch {
        // ignored: localStorage quota or security restriction
      }
    },
    [storagePrefix]
  );

  const [layoutName, setLayoutName] = useState<DomainLayoutName>(() => {
    const saved = readStored('layout', defaultLayoutName) as DomainLayoutName;
    return allowedLayouts.some((l) => l.id === saved) ? saved : defaultLayoutName;
  });

  const [activeSidebarTab, setActiveSidebarTab] = useState<'info' | 'orbits' | 'visibility' | 'settings'>('info');
  const [isInspectorCollapsed, setIsInspectorCollapsed] = useState(false);
  const [isEdgeInspectorCollapsed, setIsEdgeInspectorCollapsed] = useState(false);

  const [searchQuery, setSearchQuery] = useState('');
  const [selectedNodeId, setSelectedNodeId] = useState<string | null>(null);
  const [selectedEdgeId, setSelectedEdgeId] = useState<string | null>(null);

  const [airFactor, setAirFactor] = useState<number>(() => {
    const v = parseFloat(readStored('air_v2', '1.0'));
    return Number.isFinite(v) && v >= 0.1 && v <= 3.0 ? v : 1.0;
  });

  const [orbitGapFactor, setOrbitGapFactor] = useState<number>(() => {
    const v = parseFloat(readStored('orbitGap_v2', '1.0'));
    return Number.isFinite(v) && v >= 0.6 && v <= 2.0 ? v : 1.0;
  });

  const [spacingFactor, setSpacingFactor] = useState<number>(() => {
    const v = parseFloat(readStored('spacing', '1.0'));
    return Number.isFinite(v) && v >= 0.4 && v <= 3.5 ? v : 1.0;
  });

  const [orbitDistance, setOrbitDistance] = useState<number>(() => {
    const v = parseInt(readStored('orbitDistance', '280'), 10);
    return Number.isFinite(v) && v >= 120 && v <= 800 ? v : 280;
  });

  const [minOrbitNodeDistance, setMinOrbitNodeDistance] = useState<number>(() => {
    const v = parseInt(readStored('minOrbitNodeDistance', '115'), 10);
    return Number.isFinite(v) && v >= 50 && v <= 400 ? v : 115;
  });

  const [autoRelayoutOnFilter, setAutoRelayoutOnFilter] = useState<boolean>(() => {
    return readStored('autoRelayout', 'true') !== 'false';
  });

  const [orbitConfig, setOrbitConfig] = useState<OrbitConfig>(() => {
    const raw = readStored('orbitConfig', '');
    if (raw) {
      try {
        return sanitizeOrbitConfig(JSON.parse(raw));
      } catch {
        // ignored: malformed persisted orbit config JSON
      }
    }
    return defaultOrbitConfig;
  });

  const [hiddenOrbitTiers, setHiddenOrbitTiers] = useState<Set<number>>(new Set());
  const [hiddenNodeIds, setHiddenNodeIds] = useState<Set<string>>(new Set());
  const [hiddenTypes, setHiddenTypes] = useState<Set<EntityKind>>(new Set());
  const [hideIsolatedNodes, setHideIsolatedNodes] = useState<boolean>(false);

  const [groupedTypes, setGroupedTypes] = useState<Set<EntityKind>>(() => {
    try {
      const saved = readStored(KEY_GROUPED_TYPES, EMPTY_STR);
      if (saved) {
        const parsed = JSON.parse(saved);
        if (Array.isArray(parsed)) return new Set<EntityKind>(parsed);
      }
    } catch {
      // ignored
    }
    return new Set<EntityKind>();
  });

  const [customGroups, setCustomGroups] = useState<CustomNodeGroup[]>(() => {
    try {
      const saved = readStored(KEY_CUSTOM_GROUPS, EMPTY_STR);
      if (saved) {
        const parsed = JSON.parse(saved);
        if (Array.isArray(parsed)) return parsed;
      }
    } catch {
      // ignored
    }
    return [];
  });

  const [multiSelectedNodeIds, setMultiSelectedNodeIds] = useState<Set<string>>(new Set());
  const [floatingGroupName, setFloatingGroupName] = useState(EMPTY_STR);
  const multiSelectedNodeIdsRef = useRef(multiSelectedNodeIds);
  multiSelectedNodeIdsRef.current = multiSelectedNodeIds;
  const effectiveDetailMapRef = useRef<Map<string, SelectedNodeDetail>>(new Map());

  const [contextMenu, setContextMenu] = useState<UniversalGraphContextMenuState | null>(null);
  const [isAddGroupSubmenuOpen, setIsAddGroupSubmenuOpen] = useState(false);

  useEffect(() => {
    if (!contextMenu) {
      setIsAddGroupSubmenuOpen(false);
    }
  }, [contextMenu]);

  useEffect(() => {
    writeStored(KEY_GROUPED_TYPES, JSON.stringify(Array.from(groupedTypes)));
  }, [groupedTypes, writeStored]);

  // Propagate type hiding/grouping to server query when the graph is server-guarded or server-pre-grouped
  const prevServerTypeFiltersKeyRef = useRef<string>('');
  useEffect(() => {
    if (!onTypeFiltersChange) return;
    const isServerManaged =
      graph?.metadata?.graphTooLarge === 'true' ||
      Boolean(graph?.metadata?.serverGroupedTypes) ||
      Boolean(graph?.metadata?.serverHiddenTypes);
    const hiddenArr = Array.from(hiddenTypes).sort();
    const groupedArr = Array.from(groupedTypes).sort();
    const key = `${hiddenArr.join(',')}|${groupedArr.join(',')}`;
    if (prevServerTypeFiltersKeyRef.current === '') {
      prevServerTypeFiltersKeyRef.current = key;
      return;
    }
    if (key === prevServerTypeFiltersKeyRef.current) return;
    prevServerTypeFiltersKeyRef.current = key;
    if (isServerManaged) {
      onTypeFiltersChange({ hiddenTypes: hiddenArr, groupedTypes: groupedArr });
    }
  }, [hiddenTypes, groupedTypes, graph?.metadata?.graphTooLarge, graph?.metadata?.serverGroupedTypes, graph?.metadata?.serverHiddenTypes, onTypeFiltersChange]);

  useEffect(() => {
    writeStored(KEY_CUSTOM_GROUPS, JSON.stringify(customGroups));
  }, [customGroups, writeStored]);

  useEffect(() => {
    if (!cyRef.current) return;
    const cy = cyRef.current;
    cy.batch(() => {
      cy.nodes().forEach((node) => {
        if (multiSelectedNodeIds.has(node.id())) {
          node.addClass(CLS_MULTI_SELECTED);
        } else {
          node.removeClass(CLS_MULTI_SELECTED);
        }
      });
    });
  }, [multiSelectedNodeIds]);

  const toggleTypeGrouping = useCallback((kind: EntityKind) => {
    setGroupedTypes((prev) => {
      const next = new Set(prev);
      if (next.has(kind)) next.delete(kind);
      else next.add(kind);
      return next;
    });
  }, []);

  const createCustomGroup = useCallback((name: string, nodeIds: string[], rule?: SmartGroupRule) => {
    const uniqueIds = Array.from(new Set(nodeIds));
    if (uniqueIds.length === 0 && !rule) return;
    const newGroup: CustomNodeGroup = {
      id: 'cg_' + Date.now().toString(36) + '_' + Math.random().toString(36).substring(2, 6),
      name: name.trim() || `Group (${uniqueIds.length})`,
      nodeIds: uniqueIds,
      collapsed: true,
      ...(rule ? { rule } : {}),
    };
    setCustomGroups((prev) => [...prev, newGroup]);
    setMultiSelectedNodeIds(new Set());
  }, []);

  const createCustomGroups = useCallback((inputs: CustomNodeGroupInput[]) => {
    if (!inputs || inputs.length === 0) return;
    const ts = Date.now().toString(36);
    const created: CustomNodeGroup[] = inputs
      .filter((item) => item.nodeIds.length > 0 || Boolean(item.rule))
      .map((item, idx) => ({
        id: `cg_${ts}_${idx}_${Math.random().toString(36).substring(2, 6)}`,
        name: item.name.trim() || `Group (${item.nodeIds.length})`,
        nodeIds: Array.from(new Set(item.nodeIds)),
        collapsed: true,
        ...(item.rule ? { rule: item.rule } : {}),
        ...(item.batchId ? { batchId: item.batchId } : {}),
        ...(item.batchLabel ? { batchLabel: item.batchLabel } : {}),
      }));
    if (created.length === 0) return;
    setCustomGroups((prev) => [...prev, ...created]);
    setMultiSelectedNodeIds(new Set());
  }, []);

  const toggleCustomGroupCollapse = useCallback((groupId: string) => {
    setCustomGroups((prev) =>
      prev.map((g) => (g.id === groupId ? { ...g, collapsed: !g.collapsed } : g))
    );
  }, []);

  const deleteCustomGroup = useCallback((groupId: string) => {
    setCustomGroups((prev) => prev.filter((g) => g.id !== groupId));
  }, []);

  const deleteCustomGroupBatch = useCallback((batchId: string) => {
    setCustomGroups((prev) => prev.filter((g) => g.batchId !== batchId));
  }, []);

  const removeNodeFromCustomGroup = useCallback((groupId: string, nodeId: string) => {
    setCustomGroups((prev) =>
      prev
        .map((g) => {
          if (g.id !== groupId) return g;
          return { ...g, nodeIds: g.nodeIds.filter((id) => id !== nodeId) };
        })
        .filter((g) => g.nodeIds.length > 0)
    );
  }, []);

  const addNodesToCustomGroup = useCallback((groupId: string, nodeIds: string[]) => {
    setCustomGroups((prev) =>
      prev.map((g) => {
        if (g.id !== groupId) return g;
        const set = new Set(g.nodeIds);
        for (const id of nodeIds) set.add(id);
        return { ...g, nodeIds: Array.from(set) };
      })
    );
    setMultiSelectedNodeIds(new Set());
  }, []);

  const toggleMultiSelectedNode = useCallback((id: string) => {
    setMultiSelectedNodeIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }, []);

  const clearMultiSelection = useCallback(() => {
    setMultiSelectedNodeIds(new Set());
  }, []);

  const [nodeContentMode, setNodeContentMode] = useState<NodeContentMode>(() => {
    const v = readStored('nodeContentMode', defaultNodeContentMode);
    return v === 'icon' || v === 'code' || v === 'icon-code' || v === 'metric' ? v : defaultNodeContentMode;
  });

  const [nodeSizingMode, setNodeSizingMode] = useState<NodeSizingMode>(() => {
    const v = readStored('nodeSizingMode', defaultNodeSizingMode);
    return v === 'uniform' || v === 'sqrt-weight' || v === 'degree' ? v : defaultNodeSizingMode;
  });

  const [edgeCurveMode, setEdgeCurveMode] = useState<EdgeCurveMode>(() => {
    const v = readStored('edgeCurveMode', 'bezier');
    return v === 'straight' || v === 'bezier' || v === 'avoid-inner' ? v : 'bezier';
  });

  const [edgeLabelsOnHover, setEdgeLabelsOnHover] = useState<boolean>(() => {
    return readStored('edgeLabelsOnHover', 'true') !== 'false';
  });

  const [baseIconSize, setBaseIconSize] = useState<number>(() => {
    const v = parseInt(readStored('baseIconSize', '48'), 10);
    return Number.isFinite(v) && v >= 28 && v <= 84 ? v : 48;
  });

  const [fontSize, setFontSize] = useState<number>(() => {
    const v = parseInt(readStored('fontSize', '15'), 10);
    return Number.isFinite(v) && v >= 7 && v <= 36 ? v : 15;
  });

  const [labelScale, setLabelScale] = useState<number>(() => {
    const v = parseFloat(readStored('labelScale', '1.0'));
    return Number.isFinite(v) && v >= 0.5 && v <= 1.8 ? v : 1.0;
  });

  const [nodeLabelMode, setNodeLabelMode] = useState<NodeLabelMode>(() => {
    const saved = readStored('nodeLabelMode', '');
    if (saved === 'show' || saved === 'hover' || saved === 'hide') return saved;
    return readStored('showNodeLabels', 'true') === 'false' ? 'hide' : 'show';
  });

  const [curveFactor, setCurveFactor] = useState<number>(() => {
    const v = parseInt(readStored('curveFactor', '35'), 10);
    return Number.isFinite(v) && v >= 0 && v <= 100 ? v : 35;
  });

  const [wheelSensitivity, setWheelSensitivity] = useState<number>(() => {
    const v = parseFloat(readStored('wheelSensitivity', '1.0'));
    return Number.isFinite(v) && v >= 0.5 && v <= 3.0 ? v : 1.0;
  });

  const [relayoutCounter, setRelayoutCounter] = useState(0);

  const containerRef = useRef<HTMLDivElement>(null);
  const cyRef = useRef<Core | null>(null);
  const wheelSensitivityRef = useRef(wheelSensitivity);
  wheelSensitivityRef.current = wheelSensitivity;

  const [cyTransform, setCyTransform] = useState<{ pan: { x: number; y: number }; zoom: number }>({
    pan: { x: 0, y: 0 },
    zoom: 1,
  });
  const mermaidRef = useRef<DomainMermaidHandle | null>(null);
  const [mermaidDirection, setMermaidDirection] = useState<MermaidDirection>('TD');
  const [mermaidShowCode, setMermaidShowCode] = useState<boolean>(false);
  const [mermaidCopied, setMermaidCopied] = useState<boolean>(false);

  const [concentricGuides, setConcentricGuides] = useState<ConcentricOrbitGuide[]>([]);
  const [concentricPositions, setConcentricPositions] = useState<Map<string, { x: number; y: number }>>(new Map());
  const [swimlaneGuides, setSwimlaneGuides] = useState<SwimlaneGuide[]>([]);
  const [orbitLegendItems, setOrbitLegendItems] = useState<OrbitLegendItem[]>([]);

  const customTitlesByTier = useMemo<Record<number, string>>(() => {
    const map: Record<number, string> = {};
    for (const td of tierDefinitions ?? []) {
      map[td.tier] = td.title;
    }
    for (const n of graph?.nodes ?? []) {
      const p = n.properties ?? {};
      const t = Number(p.tier ?? p.echelon_tier);
      const lbl = p.tier_label;
      if (Number.isInteger(t) && t >= 0 && lbl) {
        map[t] = lbl;
      }
    }
    return map;
  }, [tierDefinitions, graph]);

  // Parse raw graph into rich SelectedNodeDetail & RawEdgeInfo models
  const parsedGraph = useMemo(
    () => parseUniversalGraph(graph, customTitlesByTier),
    [graph, customTitlesByTier]
  );

  const getDownstreamNodeIds = useCallback(
    (rootNodeId: string): string[] => {
      const downstreamIds: string[] = [];
      const queue = [rootNodeId];
      const visited = new Set<string>([rootNodeId]);

      while (queue.length > 0) {
        const curr = queue.shift()!;
        const outgoing = parsedGraph.outAdj.get(curr) || [];
        for (const target of outgoing) {
          if (!visited.has(target)) {
            visited.add(target);
            downstreamIds.push(target);
            queue.push(target);
          }
        }
      }
      return downstreamIds;
    },
    [parsedGraph.outAdj]
  );

  const hideNode = useCallback(
    (nodeId: string) => {
      const groupDetail = effectiveDetailMapRef.current.get(nodeId);
      const isClientGroup =
        nodeId.startsWith(CUSTOM_GROUP_PREFIX) || nodeId.startsWith(KIND_GROUP_PREFIX);
      let idsToHide: string[] = [nodeId];
      if (isClientGroup) {
        if (groupDetail?.memberIds && groupDetail.memberIds.length > 0) {
          idsToHide = groupDetail.memberIds;
        } else if (nodeId.startsWith(CUSTOM_GROUP_PREFIX)) {
          const cgId = nodeId.slice(CUSTOM_GROUP_PREFIX.length);
          const cg = customGroups.find((g) => g.id === cgId);
          if (cg && cg.nodeIds.length > 0) {
            idsToHide = cg.nodeIds;
          }
        }
      }
      setHiddenNodeIds((prev) => {
        const next = new Set(prev);
        for (const id of idsToHide) next.add(id);
        return next;
      });
      setSelectedNodeId((curr) => (curr === nodeId ? null : curr));
      setContextMenu(null);
      cyRef.current?.elements().removeClass(CLS_HIGHLIGHTED_DIMMED);
    },
    [customGroups]
  );

  const hideDownstreamNodes = useCallback(
    (rootNodeId: string) => {
      const downstreamIds = getDownstreamNodeIds(rootNodeId);
      if (downstreamIds.length > 0) {
        setHiddenNodeIds((prev) => {
          const next = new Set(prev);
          for (const id of downstreamIds) next.add(id);
          return next;
        });
      }
      setContextMenu(null);
      cyRef.current?.elements().removeClass(CLS_HIGHLIGHTED_DIMMED);
    },
    [getDownstreamNodeIds]
  );

  const hideAllOfKind = useCallback((kind: EntityKind) => {
    setHiddenTypes((prev) => new Set(prev).add(kind));
    setContextMenu(null);
    cyRef.current?.elements().removeClass(CLS_HIGHLIGHTED_DIMMED);
  }, []);

  // Filter visible nodes, synthesize custom & category group nodes, and bundle edges
  const { visibleNodes, visibleEdges, edgeDetailMap, effectiveRawEdges, effectiveDetailMap } = useMemo(() => {
    const res = computeUniversalVisibleGraph({
      parsedGraph,
      hiddenNodeIds,
      hiddenTypes,
      hiddenOrbitTiers,
      hideIsolatedNodes,
      groupedTypes,
      customGroups,
      orbitConfig,
      customTitlesByTier,
      baseIconSize,
      nodeSizingMode,
      nodeContentMode,
    });
    effectiveDetailMapRef.current = res.effectiveDetailMap;
    return res;
  }, [
    parsedGraph,
    hiddenNodeIds,
    hiddenTypes,
    hiddenOrbitTiers,
    hideIsolatedNodes,
    groupedTypes,
    customGroups,
    orbitConfig,
    customTitlesByTier,
    baseIconSize,
    nodeSizingMode,
    nodeContentMode,
  ]);

  const sizeGuard = useMemo(
    () =>
      evaluateGraphSizeGuard({
        graph,
        nodeCount: visibleNodes.length,
        edgeCount: visibleEdges.length,
        limits: graphLimits,
        profile: layoutName === 'mermaid' ? 'mermaid' : 'canvas',
        forceBypass: localForceRender,
      }),
    [graph, visibleNodes.length, visibleEdges.length, graphLimits, layoutName, localForceRender]
  );

  const handleGuardLoadAnyway = useCallback(() => {
    if (sizeGuard.isServerGuarded && onForceLoad) {
      onForceLoad();
    } else {
      setLocalForceRender(true);
    }
  }, [sizeGuard.isServerGuarded, onForceLoad]);

  const selectedNode = useMemo(
    () => (selectedNodeId ? effectiveDetailMap.get(selectedNodeId) ?? null : null),
    [selectedNodeId, effectiveDetailMap]
  );

  const selectedEdge = useMemo(
    () => (selectedEdgeId ? edgeDetailMap.get(selectedEdgeId) ?? null : null),
    [selectedEdgeId, edgeDetailMap]
  );

  const hiddenCount = useMemo(() => {
    let count = 0;
    for (const [id, detail] of parsedGraph.detailMap.entries()) {
      const effTier = effectiveOrbitTier(orbitConfig, detail.kind, detail.tier ?? 2);
      if (
        hiddenNodeIds.has(id) ||
        hiddenTypes.has(detail.kind) ||
        hiddenOrbitTiers.has(effTier)
      ) {
        count++;
      }
    }
    return count;
  }, [parsedGraph.detailMap, orbitConfig, hiddenNodeIds, hiddenTypes, hiddenOrbitTiers]);

  // Handlers for settings and layout
  const handleLayoutChange = useCallback(
    (next: DomainLayoutName) => {
      setLayoutName(next);
      writeStored('layout', next);
    },
    [writeStored]
  );

  const handleSpacingChange = useCallback(
    (factor: number) => {
      const clamped = Math.max(0.4, Math.min(3.5, +factor.toFixed(2)));
      setSpacingFactor(clamped);
      writeStored('spacing', String(clamped));
    },
    [writeStored]
  );

  const handleOrbitDistanceChange = useCallback(
    (dist: number) => {
      const clamped = Math.max(120, Math.min(800, Math.round(dist)));
      setOrbitDistance(clamped);
      writeStored('orbitDistance', String(clamped));
    },
    [writeStored]
  );

  const handleMinOrbitNodeDistanceChange = useCallback(
    (dist: number) => {
      const clamped = Math.max(50, Math.min(400, Math.round(dist)));
      setMinOrbitNodeDistance(clamped);
      writeStored('minOrbitNodeDistance', String(clamped));
    },
    [writeStored]
  );

  const handleNodeContentModeChange = useCallback(
    (mode: NodeContentMode) => {
      setNodeContentMode(mode);
      writeStored('nodeContentMode', mode);
    },
    [writeStored]
  );

  const handleNodeSizingModeChange = useCallback(
    (mode: NodeSizingMode) => {
      setNodeSizingMode(mode);
      writeStored('nodeSizingMode', mode);
    },
    [writeStored]
  );

  const handleEdgeCurveModeChange = useCallback(
    (mode: EdgeCurveMode) => {
      setEdgeCurveMode(mode);
      writeStored('edgeCurveMode', mode);
      applyEdgeCurveMode(cyRef.current, mode, { x: 0, y: 0 }, curveFactor);
    },
    [writeStored, curveFactor]
  );

  const handleEdgeLabelsOnHoverChange = useCallback(
    (onHover: boolean) => {
      setEdgeLabelsOnHover(onHover);
      writeStored('edgeLabelsOnHover', String(onHover));
      applyEdgeLabelVisibility(cyRef.current, onHover);
    },
    [writeStored]
  );

  const handleBaseIconSizeChange = useCallback(
    (size: number) => {
      const clamped = Math.max(28, Math.min(84, Math.round(size)));
      setBaseIconSize(clamped);
      writeStored('baseIconSize', String(clamped));
    },
    [writeStored]
  );

  const handleFontSizeChange = useCallback(
    (size: number) => {
      const clamped = Math.max(7, Math.min(36, Math.round(size)));
      setFontSize(clamped);
      writeStored('fontSize', String(clamped));
      const eff = Math.max(8, Math.round(clamped * labelScale));
      cyRef.current?.nodes().style('font-size', `${eff}px`).style('text-max-width', `${Math.max(130, Math.round(eff * 12))}px`);
    },
    [writeStored, labelScale]
  );

  const handleLabelScaleChange = useCallback(
    (scale: number) => {
      const clamped = Math.max(0.5, Math.min(1.8, Math.round(scale * 20) / 20));
      setLabelScale(clamped);
      writeStored('labelScale', String(clamped));
      const eff = Math.max(8, Math.round(fontSize * clamped));
      cyRef.current?.nodes().style('font-size', `${eff}px`).style('text-max-width', `${Math.max(130, Math.round(eff * 12))}px`);
    },
    [writeStored, fontSize]
  );

  const handleNodeLabelModeChange = useCallback(
    (mode: NodeLabelMode) => {
      setNodeLabelMode(mode);
      writeStored('nodeLabelMode', mode);
      applyNodeLabelMode(cyRef.current, mode);
    },
    [writeStored]
  );

  const handleCurveFactorChange = useCallback(
    (factor: number) => {
      const clamped = Math.max(0, Math.min(100, Math.round(factor)));
      setCurveFactor(clamped);
      writeStored('curveFactor', String(clamped));
      applyEdgeCurveMode(cyRef.current, edgeCurveMode, { x: 0, y: 0 }, clamped);
    },
    [writeStored, edgeCurveMode]
  );

  const handleWheelSensitivityChange = useCallback(
    (sens: number) => {
      const clamped = Math.max(0.5, Math.min(3.0, +sens.toFixed(1)));
      setWheelSensitivity(clamped);
      writeStored('wheelSensitivity', String(clamped));
    },
    [writeStored]
  );

  // Sync state with InspectorSidebarView
  const buildInspectorSyncedState = useCallback(() => {
    const inspectorOverview = inspectorOverviewSlot
      ? {
          title: inspectorOverviewSlot.title,
          subtitle: inspectorOverviewSlot.subtitle,
          icon: inspectorOverviewSlot.icon,
          metrics: inspectorOverviewSlot.metrics.map((m) => ({
            label: m.label,
            value: m.value,
            color: m.color,
          })),
          actionBanner: inspectorOverviewSlot.actionBanner
            ? {
                text: inspectorOverviewSlot.actionBanner.text,
                actionLabel: inspectorOverviewSlot.actionBanner.actionLabel,
                isActive: inspectorOverviewSlot.actionBanner.isActive,
                presetId: inspectorOverviewSlot.actionBanner.presetId,
              }
            : undefined,
        }
      : undefined;

    const customVisibilityPresets = visibilityPresetsSlot?.map((p) => ({
      id: p.id,
      label: p.label,
      description: p.description,
      icon: p.icon,
      isActive: p.isActive,
      badge: p.badge,
    }));

    return {
      hudLabel,
      hudTitle,
      isMatrixMode: false,
      effectiveSidebarTab: activeSidebarTab,
      hasOrbitLegend: orbitLegendItems.length > 0,
      orbitLegendItems,
      hiddenCount,
      selectedNode,
      selectedEdge,
      nodeDetailEntries: sizeGuard.isGuarded ? [] : Array.from(effectiveDetailMap.entries()),
      rawEdges: sizeGuard.isGuarded ? [] : effectiveRawEdges,
      isInspectorCollapsed,
      isEdgeInspectorCollapsed,
      availableDomains: [],
      layoutName,
      spacingFactor,
      airFactor,
      orbitGapFactor,
      orbitDistance,
      minOrbitNodeDistance,
      autoRelayoutOnFilter,
      orbitConfig,
      defaultOrbitConfig,
      hiddenOrbitTiers: Array.from(hiddenOrbitTiers),
      echelonEntries: Array.from(parsedGraph.echelonMap.entries()),
      hiddenNodeIds: Array.from(hiddenNodeIds),
      hiddenTypes: Array.from(hiddenTypes),
      hideSingleConnectionDbs: false,
      hideIsolatedNodes,
      showTransitiveEdges: false,
      counts: {},
      groupedTypes: Array.from(groupedTypes),
      customGroups,
      nodeContentMode,
      nodeSizingMode,
      edgeCurveMode,
      edgeLabelsOnHover,
      baseIconSize,
      fontSize,
      labelScale,
      nodeLabelMode,
      curveFactor,
      wheelSensitivity,
      inspectorOverview,
      customVisibilityPresets,
    };
  }, [
    hudLabel,
    hudTitle,
    activeSidebarTab,
    orbitLegendItems,
    hiddenCount,
    selectedNode,
    selectedEdge,
    sizeGuard.isGuarded,
    effectiveDetailMap,
    parsedGraph,
    effectiveRawEdges,
    isInspectorCollapsed,
    isEdgeInspectorCollapsed,
    layoutName,
    spacingFactor,
    airFactor,
    orbitGapFactor,
    orbitDistance,
    minOrbitNodeDistance,
    autoRelayoutOnFilter,
    orbitConfig,
    defaultOrbitConfig,
    hiddenOrbitTiers,
    hiddenNodeIds,
    hiddenTypes,
    hideIsolatedNodes,
    groupedTypes,
    customGroups,
    nodeContentMode,
    nodeSizingMode,
    edgeCurveMode,
    edgeLabelsOnHover,
    baseIconSize,
    fontSize,
    labelScale,
    nodeLabelMode,
    curveFactor,
    wheelSensitivity,
    inspectorOverviewSlot,
    visibilityPresetsSlot,
  ]);

  const buildInspectorSyncedStateRef = useRef(buildInspectorSyncedState);
  buildInspectorSyncedStateRef.current = buildInspectorSyncedState;

  useEffect(() => {
    getVsCodeApi()?.postMessage({
      type: 'SYNC_INSPECTOR_STATE',
      state: buildInspectorSyncedState(),
    });
  }, [buildInspectorSyncedState]);

  // Listen to InspectorSidebarView actions
  const actionContextRef = useRef({
    parsedGraph,
    effectiveDetailMap,
    visibilityPresetsSlot,
    inspectorOverviewSlot,
    defaultOrbitConfig,
    onOpenFile,
    onSelectNode,
    handleLayoutChange,
    handleSpacingChange,
    handleOrbitDistanceChange,
    handleMinOrbitNodeDistanceChange,
    handleNodeContentModeChange,
    handleNodeSizingModeChange,
    handleEdgeCurveModeChange,
    handleEdgeLabelsOnHoverChange,
    handleBaseIconSizeChange,
    handleFontSizeChange,
    handleLabelScaleChange,
    handleNodeLabelModeChange,
    handleCurveFactorChange,
    handleWheelSensitivityChange,
    toggleTypeGrouping,
    createCustomGroup,
    createCustomGroups,
    toggleCustomGroupCollapse,
    deleteCustomGroup,
    deleteCustomGroupBatch,
    removeNodeFromCustomGroup,
    writeStored,
  });
  actionContextRef.current = {
    parsedGraph,
    effectiveDetailMap,
    visibilityPresetsSlot,
    inspectorOverviewSlot,
    defaultOrbitConfig,
    onOpenFile,
    onSelectNode,
    handleLayoutChange,
    handleSpacingChange,
    handleOrbitDistanceChange,
    handleMinOrbitNodeDistanceChange,
    handleNodeContentModeChange,
    handleNodeSizingModeChange,
    handleEdgeCurveModeChange,
    handleEdgeLabelsOnHoverChange,
    handleBaseIconSizeChange,
    handleFontSizeChange,
    handleLabelScaleChange,
    handleNodeLabelModeChange,
    handleCurveFactorChange,
    handleWheelSensitivityChange,
    toggleTypeGrouping,
    createCustomGroup,
    createCustomGroups,
    toggleCustomGroupCollapse,
    deleteCustomGroup,
    deleteCustomGroupBatch,
    removeNodeFromCustomGroup,
    writeStored,
  };

  useEffect(() => {
    const onMessage = (event: MessageEvent) => {
      const msg = event.data;
      if (msg?.type === 'REQUEST_INSPECTOR_SYNC') {
        getVsCodeApi()?.postMessage({
          type: 'SYNC_INSPECTOR_STATE',
          state: buildInspectorSyncedStateRef.current(),
        });
        return;
      }
      if (msg?.type !== 'INSPECTOR_ACTION' || !msg.action) return;
      const act = msg.action;
      const ctx = actionContextRef.current;

      switch (act.type) {
        case 'SET_SIDEBAR_TAB':
          setActiveSidebarTab(act.tab);
          break;
        case 'SET_INSPECTOR_COLLAPSED':
          setIsInspectorCollapsed(Boolean(act.collapsed));
          break;
        case 'SET_EDGE_INSPECTOR_COLLAPSED':
          setIsEdgeInspectorCollapsed(Boolean(act.collapsed));
          break;
        case 'SELECT_NODE': {
          const nid = act.node?.id ?? act.nodeId ?? null;
          setSelectedNodeId(nid);
          setSelectedEdgeId(null);
          if (nid && cyRef.current) {
            const cyNode = cyRef.current.getElementById(nid);
            cyRef.current.elements().unselect();
            cyNode.select();
          }
          break;
        }
        case 'SELECT_NODE_BY_ID': {
          const nid = act.id;
          setSelectedNodeId(nid);
          setSelectedEdgeId(null);
          if (nid && cyRef.current) {
            const cyNode = cyRef.current.getElementById(nid);
            cyRef.current.elements().unselect();
            cyNode.select();
            if (cyNode.nonempty()) {
              cyRef.current.animate({ center: { eles: cyNode }, duration: 250 });
            }
          }
          break;
        }
        case 'SELECT_EDGE': {
          setSelectedEdgeId(act.edge?.id ?? null);
          setSelectedNodeId(null);
          break;
        }
        case 'CLEAR_SELECTION':
          cyRef.current?.elements().unselect();
          cyRef.current?.elements().removeClass('highlighted dimmed');
          setSelectedNodeId(null);
          setSelectedEdgeId(null);
          ctx.onSelectNode?.(null);
          break;
        case 'CLEAR_GRAPH_HIGHLIGHT':
          cyRef.current?.elements().removeClass('highlighted dimmed');
          break;
        case 'HIDE_NODE':
          if (act.id) {
            setHiddenNodeIds((prev) => new Set(prev).add(act.id));
            if (selectedNodeId === act.id) setSelectedNodeId(null);
          }
          break;
        case 'UNHIDE_NODE':
          if (act.id) {
            setHiddenNodeIds((prev) => {
              const next = new Set(prev);
              next.delete(act.id);
              return next;
            });
          }
          break;
        case 'RESTORE_ALL_HIDDEN':
          setHiddenNodeIds(new Set());
          setHiddenTypes(new Set());
          setHiddenOrbitTiers(new Set());
          setHideIsolatedNodes(false);
          break;
        case 'TOGGLE_TYPE_VISIBILITY':
          if (act.kind) {
            setHiddenTypes((prev) => {
              const next = new Set(prev);
              if (next.has(act.kind)) next.delete(act.kind);
              else next.add(act.kind);
              return next;
            });
          }
          break;
        case 'TOGGLE_ISOLATED_NODES':
          setHideIsolatedNodes((prev) => !prev);
          break;
        case 'TOGGLE_TYPE_GROUPING':
          if (act.kind) {
            ctx.toggleTypeGrouping(act.kind);
          }
          break;
        case 'CREATE_CUSTOM_GROUP':
          if (Array.isArray(act.nodeIds)) {
            ctx.createCustomGroup(act.name || '', act.nodeIds, act.rule);
          }
          break;
        case 'CREATE_CUSTOM_GROUPS':
          if (Array.isArray(act.groups)) {
            ctx.createCustomGroups(act.groups);
          }
          break;
        case 'TOGGLE_CUSTOM_GROUP_COLLAPSE':
          if (act.groupId) {
            ctx.toggleCustomGroupCollapse(act.groupId);
          }
          break;
        case 'DELETE_CUSTOM_GROUP':
          if (act.groupId) {
            ctx.deleteCustomGroup(act.groupId);
            if (selectedNodeId === `group:custom:${act.groupId}`) {
              setSelectedNodeId(null);
            }
          }
          break;
        case 'DELETE_CUSTOM_GROUP_BATCH':
          if (act.batchId) {
            ctx.deleteCustomGroupBatch(act.batchId);
            setSelectedNodeId(null);
          }
          break;
        case 'UNGROUP_NODE': {
          const node = act.node;
          if (node?.id?.startsWith('group:custom:')) {
            const cId = node.customGroupId || node.id.replace('group:custom:', '');
            ctx.deleteCustomGroup(cId);
          } else if (node?.id?.startsWith('group:kind:') || node?.groupKind) {
            const kind = (node.groupKind || node.id.replace('group:kind:', '')) as EntityKind;
            ctx.toggleTypeGrouping(kind);
          }
          setSelectedNodeId(null);
          break;
        }
        case 'REMOVE_FROM_GROUP': {
          if (act.groupId && act.memberId) {
            const cId = act.groupId.startsWith('group:custom:')
              ? act.groupId.replace('group:custom:', '')
              : act.groupId;
            ctx.removeNodeFromCustomGroup(cId, act.memberId);
          }
          break;
        }
        case 'APPLY_ORBIT_CONFIG':
          if (act.resetHidden) {
            setOrbitConfig(ctx.defaultOrbitConfig);
            setHiddenOrbitTiers(new Set());
            ctx.writeStored('orbitConfig', '');
          } else if (act.next) {
            setOrbitConfig(act.next);
            ctx.writeStored('orbitConfig', JSON.stringify(act.next));
            if (Array.isArray(act.clearHiddenFor) && act.clearHiddenFor.length > 0) {
              setHiddenOrbitTiers((prev) => {
                const copy = new Set(prev);
                for (const t of act.clearHiddenFor) copy.delete(Number(t));
                return copy;
              });
            }
          }
          break;
        case 'TOGGLE_ORBIT_VISIBILITY':
          if (typeof act.levelIndex === 'number') {
            setHiddenOrbitTiers((prev) => {
              const next = new Set(prev);
              if (next.has(act.levelIndex)) next.delete(act.levelIndex);
              else next.add(act.levelIndex);
              return next;
            });
          }
          break;
        case 'HIGHLIGHT_ORBIT_NODES':
          if (Array.isArray(act.nodeIds) && cyRef.current) {
            const cy = cyRef.current;
            const idSet = new Set<string>(act.nodeIds);
            cy.batch(() => {
              cy.elements().removeClass('highlighted').addClass('dimmed');
              cy.nodes().forEach((n) => {
                if (idSet.has(n.id())) {
                  n.removeClass('dimmed').addClass('highlighted');
                }
              });
            });
          }
          break;
        case 'CLEAR_ORBIT_HIGHLIGHT':
          cyRef.current?.elements().removeClass('highlighted dimmed');
          break;
        case 'SET_LAYOUT':
          if (act.layoutName) ctx.handleLayoutChange(act.layoutName);
          break;
        case 'SET_SPACING':
          if (typeof act.spacingFactor === 'number') {
            const cAir = Math.max(0.1, Math.min(3.0, Math.round(act.spacingFactor * 20) / 20));
            setAirFactor(cAir);
            ctx.writeStored('air_v2', cAir.toFixed(2));
            ctx.handleSpacingChange(cAir);
          }
          break;
        case 'SET_DENSITY_PRESET':
          if (typeof act.air === 'number' && typeof act.orbitGap === 'number') {
            const cAir = Math.max(0.1, Math.min(3.0, Math.round(act.air * 20) / 20));
            const cGap = Math.max(0.6, Math.min(2.0, Math.round(act.orbitGap * 20) / 20));
            setAirFactor(cAir);
            setOrbitGapFactor(cGap);
            ctx.writeStored('air_v2', cAir.toFixed(2));
            ctx.writeStored('orbitGap_v2', cGap.toFixed(2));
            if (!layoutName.startsWith('concentric') && layoutName !== 'orbital-3d') {
              ctx.handleSpacingChange(cAir);
            }
          }
          break;
        case 'SET_ORBIT_DISTANCE':
          if (typeof act.orbitDistance === 'number') ctx.handleOrbitDistanceChange(act.orbitDistance);
          break;
        case 'SET_MIN_ORBIT_NODE_DISTANCE':
          if (typeof act.minOrbitNodeDistance === 'number')
            ctx.handleMinOrbitNodeDistanceChange(act.minOrbitNodeDistance);
          break;
        case 'SET_AUTO_RELAYOUT':
          setAutoRelayoutOnFilter(Boolean(act.enabled));
          ctx.writeStored('autoRelayout', String(Boolean(act.enabled)));
          break;
        case 'FORCE_RELAYOUT':
          setRelayoutCounter((c) => c + 1);
          break;
        case 'SET_NODE_CONTENT_MODE':
          if (act.mode) ctx.handleNodeContentModeChange(act.mode);
          break;
        case 'SET_NODE_SIZING_MODE':
          if (act.mode) ctx.handleNodeSizingModeChange(act.mode);
          break;
        case 'SET_EDGE_CURVE_MODE':
          if (act.mode) ctx.handleEdgeCurveModeChange(act.mode);
          break;
        case 'SET_EDGE_LABELS_ON_HOVER':
          ctx.handleEdgeLabelsOnHoverChange(Boolean(act.onHover));
          break;
        case 'SET_BASE_ICON_SIZE':
          if (typeof act.size === 'number') ctx.handleBaseIconSizeChange(act.size);
          break;
        case 'SET_FONT_SIZE':
          if (typeof act.fontSize === 'number') ctx.handleFontSizeChange(act.fontSize);
          break;
        case 'SET_LABEL_SCALE':
          if (typeof act.labelScale === 'number') ctx.handleLabelScaleChange(act.labelScale);
          break;
        case 'SET_NODE_LABEL_MODE':
          if (act.mode) ctx.handleNodeLabelModeChange(act.mode);
          break;
        case 'SET_CURVE_FACTOR':
          if (typeof act.curveFactor === 'number') ctx.handleCurveFactorChange(act.curveFactor);
          break;
        case 'SET_WHEEL_SENSITIVITY':
          if (typeof act.wheelSensitivity === 'number') ctx.handleWheelSensitivityChange(act.wheelSensitivity);
          break;
        case 'TOGGLE_CUSTOM_PRESET': {
          const preset = ctx.visibilityPresetsSlot?.find((p) => p.id === act.presetId);
          preset?.onToggle();
          break;
        }
        case 'TRIGGER_OVERVIEW_BANNER': {
          if (ctx.inspectorOverviewSlot?.actionBanner) {
            ctx.inspectorOverviewSlot.actionBanner.onAction();
          } else if (act.presetId) {
            ctx.visibilityPresetsSlot?.find((p) => p.id === act.presetId)?.onToggle();
          }
          break;
        }
        case 'OPEN_FILE':
          if (act.filePath) {
            ctx.onOpenFile?.(act.filePath, act.lineStart);
          }
          break;
      }
    };
    window.addEventListener('message', onMessage);
    return () => window.removeEventListener('message', onMessage);
  }, [selectedNodeId]);

  // Initialize Cytoscape canvas
  useEffect(() => {
    if (!containerRef.current) return;

    const cy = cytoscape({
      container: containerRef.current,
      pixelRatio: Math.max(window.devicePixelRatio || 1, 2),
      boxSelectionEnabled: false,
      autounselectify: false,
      minZoom: 0.08,
      maxZoom: 4.0,
      style: CYTOSCAPE_STYLES,
    });

    cyRef.current = cy;

    const detachWheel = attachNormalizedCytoscapeWheel(
      containerRef.current,
      () => cyRef.current,
      () => wheelSensitivityRef.current
    );

    const updateTransform = () => {
      setCyTransform({ pan: { ...cy.pan() }, zoom: cy.zoom() });
      setContextMenu(null);
    };

    cy.on('pan zoom', updateTransform);

    cy.on('mouseover', 'node', (evt: EventObject) => {
      evt.target.addClass('hovered');
    });
    cy.on('mouseout', 'node', (evt: EventObject) => {
      evt.target.removeClass('hovered');
    });
    cy.on('mouseover', 'edge', (evt: EventObject) => {
      evt.target.addClass('hovered');
    });
    cy.on('mouseout', 'edge', (evt: EventObject) => {
      evt.target.removeClass('hovered');
    });

    cy.on('tap', 'node', (evt: EventObject) => {
      setContextMenu(null);
      const node = evt.target;
      const nid = node.id();
      const origEvent = evt.originalEvent as MouseEvent | undefined;
      const isMultiKey = Boolean(origEvent && (origEvent.shiftKey || origEvent.ctrlKey || origEvent.metaKey));

      if (isMultiKey && !nid.startsWith('group:')) {
        toggleMultiSelectedNode(nid);
        return;
      }

      if (multiSelectedNodeIdsRef.current.size > 0) {
        clearMultiSelection();
      }

      setSelectedNodeId(nid);
      setSelectedEdgeId(null);
      setActiveSidebarTab('info');
      cy.batch(() => {
        cy.elements().removeClass('highlighted').addClass('dimmed');
        node.removeClass('dimmed').addClass('highlighted');
        node.connectedEdges().removeClass('dimmed').addClass('highlighted');
        node.neighborhood('node').removeClass('dimmed');
      });
      const rawNode = graph?.nodes?.find((n) => n.id === nid) ?? null;
      onSelectNode?.(rawNode);
    });

    cy.on('tap', 'edge', (evt: EventObject) => {
      setContextMenu(null);
      const edge = evt.target;
      const eid = edge.id();
      setSelectedEdgeId(eid);
      setSelectedNodeId(null);
      setActiveSidebarTab('info');
      cy.batch(() => {
        cy.elements().removeClass('highlighted').addClass('dimmed');
        edge.removeClass('dimmed').addClass('highlighted');
        edge.source().removeClass('dimmed').addClass('highlighted');
        edge.target().removeClass('dimmed').addClass('highlighted');
      });
    });

    cy.on('tap', (evt: EventObject) => {
      setContextMenu(null);
      if (evt.target === cy) {
        if (multiSelectedNodeIdsRef.current.size > 0) {
          clearMultiSelection();
        }
        cy.elements().removeClass('highlighted dimmed');
        setSelectedNodeId(null);
        setSelectedEdgeId(null);
        onSelectNode?.(null);
      }
    });

    cy.on(EVT_CXTTAP, SEL_NODE, (evt: EventObject) => {
      const node = evt.target;
      const nodeId = node.id();
      const detail =
        effectiveDetailMapRef.current.get(nodeId) ??
        actionContextRef.current.parsedGraph.detailMap.get(nodeId);
      if (!detail) return;

      const renderedPos = evt.renderedPosition;
      setContextMenu({
        x: renderedPos.x,
        y: renderedPos.y,
        nodeId: detail.id,
        nodeName: detail.displayName || detail.name,
        nodeKind: detail.kind,
      });
    });

    cy.on('dbltap', 'node', (evt: EventObject) => {
      setContextMenu(null);
      const nid = evt.target.id();
      if (nid.startsWith('group:custom:')) {
        actionContextRef.current.toggleCustomGroupCollapse(nid.replace('group:custom:', ''));
        return;
      }
      if (nid.startsWith('group:kind:')) {
        actionContextRef.current.toggleTypeGrouping(nid.replace('group:kind:', '') as EntityKind);
        return;
      }
      const detail = actionContextRef.current.parsedGraph.detailMap.get(nid);
      if (detail?.primaryFilePath) {
        actionContextRef.current.onOpenFile?.(detail.primaryFilePath, detail.primaryLineStart);
        getVsCodeApi()?.postMessage({
          type: 'OPEN_FILE',
          filePath: detail.primaryFilePath,
          lineStart: detail.primaryLineStart,
        });
      }
    });

    return () => {
      detachWheel();
      cy.destroy();
      cyRef.current = null;
    };
  }, []);

  // Populate Cytoscape elements and compute layout
  useEffect(() => {
    const cy = cyRef.current;
    if (!cy || layoutName === 'mermaid') return;

    if (sizeGuard.isGuarded) {
      cy.batch(() => {
        cy.elements().remove();
      });
      setConcentricGuides([]);
      setConcentricPositions(new Map());
      setSwimlaneGuides([]);
      setOrbitLegendItems([]);
      return;
    }

    cy.batch(() => {
      cy.elements().remove();
      if (visibleNodes.length > 0) {
        cy.add([...visibleNodes, ...visibleEdges]);
      }
      const effFont = Math.max(8, Math.round(fontSize * labelScale));
      cy.nodes()
        .style('font-size', `${effFont}px`)
        .style('text-max-width', `${Math.max(130, Math.round(effFont * 12))}px`);
    });

    applyEdgeLabelVisibility(cy, edgeLabelsOnHover);
    applyNodeLabelMode(cy, nodeLabelMode);

    if (visibleNodes.length === 0) {
      setConcentricGuides([]);
      setConcentricPositions(new Map());
      setSwimlaneGuides([]);
      setOrbitLegendItems([]);
      return;
    }

    const isUnmodifiedOrbitConfig =
      JSON.stringify(orbitConfig) === JSON.stringify(defaultOrbitConfig);
    const rawVisibleNodesInput = visibleNodes.map((n) => ({
      id: n.data.id,
      echelonTier: Number(n.data.echelonTier ?? 2),
      kind: String(n.data.kind),
      name: String(n.data.name ?? n.data.id),
      displayName: String(n.data.displayLabel ?? n.data.name ?? n.data.id),
    }));
    const activeOrbitConfig =
      isUnmodifiedOrbitConfig &&
      (layoutName.startsWith('concentric') || layoutName === 'orbital-3d')
        ? compactSparseOrbits(orbitConfig, rawVisibleNodesInput, DEFAULT_SPARSE_ORBIT_MERGE_THRESHOLD)
        : orbitConfig;
    const visibleNodesInput =
      activeOrbitConfig === orbitConfig
        ? rawVisibleNodesInput
        : rawVisibleNodesInput.map((n) => ({
            ...n,
            echelonTier: effectiveOrbitTier(activeOrbitConfig, n.kind, n.echelonTier),
          }));

    const visibleEdgesInput = visibleEdges.map((e) => ({
      source: e.data.source,
      target: e.data.target,
      category: e.data.category,
      count: Number(e.data.count ?? 1),
    }));

    const effectiveOrder = orbitOrder(activeOrbitConfig);
    const useFastLargeLayout = visibleNodesInput.length > DEFAULT_GRAPH_MAX_NODES;

    if (
      layoutName.startsWith('concentric') ||
      layoutName === 'orbital-3d' ||
      (useFastLargeLayout && layoutName !== 'swimlanes')
    ) {
      setSwimlaneGuides([]);
      const tierCountsMap = new Map<number, number>();
      const nodeTierMap = new Map<string, number>();
      let hasGroupNodes = false;
      for (const n of visibleNodesInput) {
        tierCountsMap.set(n.echelonTier, (tierCountsMap.get(n.echelonTier) ?? 0) + 1);
        nodeTierMap.set(n.id, n.echelonTier);
        if (n.kind === 'Group' || n.kind === 'Cluster') hasGroupNodes = true;
      }
      const sortedTiers = Array.from(tierCountsMap.keys()).sort((a, b) => a - b);
      const orbitCounts = sortedTiers.map((t) => tierCountsMap.get(t) ?? 1);
      const firstTier = sortedTiers[0] ?? 0;
      let o0Chords = 0;
      let crossCount = 0;
      for (const e of visibleEdgesInput) {
        const ts = nodeTierMap.get(e.source);
        const tt = nodeTierMap.get(e.target);
        if (ts === undefined || tt === undefined) continue;
        if (ts === firstTier && tt === firstTier && e.source !== e.target) o0Chords++;
        else if (ts !== tt) crossCount++;
      }
      const autoConcentric = computeAutoLayoutSizing(
        visibleNodesInput.length,
        Math.max(1, sortedTiers.length),
        Math.max(1, ...orbitCounts),
        hasGroupNodes,
        orbitCounts,
        { width: cy.width() || 960, height: cy.height() || 820 },
        {
          air: airFactor,
          orbitGap: orbitGapFactor,
          avgCrossEdges: sortedTiers.length > 1 ? crossCount / (sortedTiers.length - 1) : 0,
          orbit0HasChords: o0Chords > 0,
        }
      );
      if (autoConcentric.baseIconSize !== baseIconSize) {
        setBaseIconSize(autoConcentric.baseIconSize);
      }
      if (autoConcentric.fontSize !== fontSize) {
        setFontSize(autoConcentric.fontSize);
      }
      const effOrbitDist = autoConcentric.orbitDistance;
      const effMinArc = autoConcentric.minOrbitNodeDistance;

      let layoutResult: ConcentricLayoutResult;
      if (!useFastLargeLayout && layoutName === 'concentric-gravity') {
        layoutResult = computeConcentricGravityLayout(
          visibleNodesInput,
          visibleEdgesInput,
          1.0,
          effOrbitDist,
          effMinArc
        );
      } else if (!useFastLargeLayout && layoutName === 'concentric-onion') {
        layoutResult = computeConcentricOnionLayout(
          visibleNodesInput,
          visibleEdgesInput,
          1.0,
          effOrbitDist,
          effMinArc
        );
      } else if (!useFastLargeLayout && layoutName === 'concentric-centrality') {
        layoutResult = computeConcentricCentralityLayout(
          visibleNodesInput,
          visibleEdgesInput,
          1.0,
          effOrbitDist,
          effMinArc
        );
      } else if (!useFastLargeLayout && layoutName === 'concentric-backbone') {
        layoutResult = computeConcentricBackboneLayout(
          visibleNodesInput,
          visibleEdgesInput,
          1.0,
          effOrbitDist,
          effMinArc
        );
      } else if (useFastLargeLayout || layoutName === 'concentric-barycentric' || layoutName === 'orbital-3d') {
        layoutResult = computeConcentricBarycentricLayout(
          visibleNodesInput,
          visibleEdgesInput,
          1.0,
          effectiveOrder,
          effOrbitDist,
          effMinArc,
          customTitlesByTier
        );
      } else if (layoutName === 'concentric-equispaced') {
        layoutResult = computeConcentricEquispacedLayout(
          visibleNodesInput,
          visibleEdgesInput,
          1.0,
          effectiveOrder,
          effOrbitDist,
          effMinArc,
          customTitlesByTier
        );
      } else if (layoutName === 'concentric-polar-force') {
        layoutResult = computeConcentricPolarForceLayout(
          visibleNodesInput,
          visibleEdgesInput,
          1.0,
          effectiveOrder,
          effOrbitDist,
          effMinArc,
          customTitlesByTier
        );
      } else {
        layoutResult = computeConcentricLayout(
          visibleNodesInput,
          visibleEdgesInput,
          1.0,
          effectiveOrder,
          effOrbitDist,
          effMinArc,
          customTitlesByTier
        );
      }

      // Relabel merged orbits (only for orbit-config-tiered layouts, not self-layered experimental layouts)
      if (!isSelfLayeredConcentric(layoutName)) {
        const orbitByFirstLevel = new Map(activeOrbitConfig.orbits.map((o) => [o[0], o]));
        for (const orbit of layoutResult.populatedOrbits) {
          const entry = orbitByFirstLevel.get(orbit.levelIndex);
          if (entry && entry.length > 1) {
            const mergedTitle = orbitTitle(entry, customTitlesByTier);
            orbit.title = mergedTitle;
            orbit.label = `${orbit.shortLabel}: ${mergedTitle}`;
          }
        }
        for (const guide of layoutResult.guides) {
          const entry = orbitByFirstLevel.get(guide.levelIndex);
          if (entry && entry.length > 1) {
            const mergedTitle = orbitTitle(entry, customTitlesByTier);
            guide.title = mergedTitle;
            guide.label = `${guide.shortLabel}: ${mergedTitle}`;
          }
        }
      }

      setConcentricGuides(layoutResult.guides);
      setConcentricPositions(new Map(layoutResult.positions));
      const legendNodes: GraphCyNodeDefinition[] = [
        ...visibleNodes,
        ...parsedGraph.allCyNodes.filter((n) => {
          const nid = n.data.id as string;
          const kind = String(n.data.kind ?? '');
          const ech = effectiveOrbitTier(activeOrbitConfig, kind, n.data.echelonTier ?? parsedGraph.echelonMap.get(nid) ?? 2);
          return hiddenOrbitTiers.has(ech);
        }),
      ];
      setOrbitLegendItems(
        buildAllOrbitLegendItems(
          legendNodes,
          parsedGraph.echelonMap,
          layoutResult.populatedOrbits,
          activeOrbitConfig,
          customTitlesByTier,
          'Orbit',
          customTitlesByTier
        )
      );

      if (layoutName !== 'orbital-3d') {
        const presetLayout: cytoscape.PresetLayoutOptions = {
          name: 'preset',
          positions: Object.fromEntries(layoutResult.positions),
          fit: false,
          padding: 60,
          animate: false,
        };
        cy.layout(presetLayout).run();
        cy.resize();
        const nodeMargin = Math.max(88, Math.round(baseIconSize * 1.55));
        let maxNodeCoord = 0;
        cy.nodes().forEach((node) => {
          const p = node.position();
          const extent = Math.max(Math.abs(p.x), Math.abs(p.y)) + nodeMargin;
          if (extent > maxNodeCoord) maxNodeCoord = extent;
        });
        const fit = computeConcentricOrbitFit(
          layoutResult.guides,
          { width: cy.width(), height: cy.height() },
          {
            padding: 48,
            nodeMargin,
            extraHalfExtent: maxNodeCoord,
            minZoom: cy.minZoom(),
            maxZoom: Math.min(cy.maxZoom(), 1.4),
          }
        );
        if (fit) {
          cy.viewport(fit);
        } else {
          cy.fit(undefined, 50);
        }
      }
    } else if (layoutName === 'swimlanes') {
      setConcentricGuides([]);
      const res = computeSwimlanesLayout(
        visibleNodesInput,
        visibleEdgesInput,
        spacingFactor,
        tierDefinitions,
        effectiveOrder,
        baseIconSize
      );
      const orbitByFirstLevel = new Map(orbitConfig.orbits.map((o) => [o[0], o]));
      for (const lane of res.populatedLanes) {
        const entry = orbitByFirstLevel.get(lane.levelIndex);
        if (entry && entry.length > 1) {
          lane.title = orbitTitle(entry, customTitlesByTier);
        }
      }
      for (const guide of res.lanes) {
        const tierNum = Number(guide.id.replace('swimlane:', ''));
        const entry = orbitByFirstLevel.get(tierNum);
        if (entry && entry.length > 1) {
          guide.title = orbitTitle(entry, customTitlesByTier);
        }
      }
      setSwimlaneGuides(res.lanes);
      const swimlaneLegendNodes: GraphCyNodeDefinition[] = [
        ...visibleNodes,
        ...parsedGraph.allCyNodes.filter((n) => {
          const nid = n.data.id as string;
          const kind = String(n.data.kind ?? '');
          const ech = effectiveOrbitTier(orbitConfig, kind, n.data.echelonTier ?? parsedGraph.echelonMap.get(nid) ?? 2);
          return hiddenOrbitTiers.has(ech);
        }),
      ];
      setOrbitLegendItems(
        buildAllOrbitLegendItems(
          swimlaneLegendNodes,
          parsedGraph.echelonMap,
          res.populatedLanes.map((l) => ({
            levelIndex: l.levelIndex,
            radius: 0,
            shortLabel: `Lane ${l.levelIndex}`,
            title: l.title,
            nodeIds: l.nodeIds,
          })),
          orbitConfig,
          customTitlesByTier,
          'Lane',
          customTitlesByTier
        )
      );

      const swimlanePreset: cytoscape.PresetLayoutOptions = {
        name: 'preset',
        positions: Object.fromEntries(res.positions),
        fit: true,
        padding: 60,
        animate: false,
      };
      cy.layout(swimlanePreset).run();
    } else if (layoutName === 'dagre') {
      setConcentricGuides([]);
      setSwimlaneGuides([]);
      const dagreOptions: dagre.DagreLayoutOptions = {
        name: 'dagre',
        rankDir: 'LR',
        nodeSep: Math.round(60 * spacingFactor),
        rankSep: Math.round(120 * spacingFactor),
        padding: 50,
        animate: false,
      };
      cy.layout(dagreOptions).run();
    } else {
      setConcentricGuides([]);
      setSwimlaneGuides([]);
      cy.layout({
        name: 'cose',
        animate: false,
        padding: 50,
      }).run();
    }

    applyEdgeCurveMode(cy, edgeCurveMode, { x: 0, y: 0 }, curveFactor);
    setCyTransform({ pan: { ...cy.pan() }, zoom: cy.zoom() });
  }, [
    visibleNodes,
    visibleEdges,
    layoutName,
    spacingFactor,
    airFactor,
    orbitGapFactor,
    orbitDistance,
    minOrbitNodeDistance,
    orbitConfig,
    tierDefinitions,
    customTitlesByTier,
    baseIconSize,
    fontSize,
    edgeCurveMode,
    curveFactor,
    edgeLabelsOnHover,
    parsedGraph,
    relayoutCounter,
    sizeGuard.isGuarded,
  ]);

  // Search highlighting
  const searchMatchNodeIds = useMemo(() => {
    const q = searchQuery.trim();
    if (!q) return null;
    const set = new Set<string>();
    for (const n of visibleNodes) {
      const id = n.data.id as string;
      const detail = effectiveDetailMap.get(id);
      if (
        matchesSearchTokens(
          [detail?.displayName, detail?.name, id, detail?.kind, detail?.primaryFilePath],
          q
        )
      ) {
        set.add(id);
      }
    }
    return set;
  }, [searchQuery, visibleNodes, effectiveDetailMap]);

  const searchMatchCount = searchMatchNodeIds ? searchMatchNodeIds.size : null;

  const orbital3DNodes = useMemo(() => {
    return visibleNodes.map((n) => {
      const id = n.data.id;
      const pos = concentricPositions.get(id) ?? { x: 0, y: 0 };
      return {
        id,
        name: String(n.data.name || id),
        displayLabel: String(n.data.displayLabel || n.data.name || id),
        kind: String(n.data.kind || 'Type'),
        echelonTier: Number(n.data.echelonTier ?? 2),
        size: Number(n.data.size ?? baseIconSize),
        bgColor: String(n.data.bgColor || '#38bdf8'),
        borderColor: String(n.data.borderColor || '#38bdf8'),
        x2d: pos.x,
        y2d: pos.y,
      };
    });
  }, [visibleNodes, concentricPositions, baseIconSize]);

  const orbital3DEdges = useMemo(() => {
    return visibleEdges.map((e) => ({
      id: String(e.data.id),
      source: String(e.data.source),
      target: String(e.data.target),
      category: String(e.data.category || 'service_call'),
      label: String(e.data.label || 'CALLS'),
      count: Number(e.data.count ?? 1),
    }));
  }, [visibleEdges]);

  const orbital3DOrbits = useMemo(() => {
    return concentricGuides
      .filter((g) => !hiddenOrbitTiers.has(g.levelIndex))
      .map((g) => ({
        levelIndex: g.levelIndex,
        radius: g.radius,
        shortLabel: g.shortLabel || (g.label.includes(':') ? g.label.split(':')[0] : g.label),
        title: g.title,
        color: '#38bdf8',
      }));
  }, [concentricGuides, hiddenOrbitTiers]);

  const handle3DSelectNode = useCallback(
    (nid: string | null, isMultiKey: boolean) => {
      setContextMenu(null);
      if (isMultiKey && nid && !nid.startsWith('group:')) {
        toggleMultiSelectedNode(nid);
        return;
      }
      if (multiSelectedNodeIdsRef.current.size > 0) {
        clearMultiSelection();
      }
      setSelectedNodeId(nid);
      setSelectedEdgeId(null);
      if (nid) {
        const infoTab = 'info' as const;
        setActiveSidebarTab(infoTab);
      }
      const rawNode = nid ? graph?.nodes?.find((n) => n.id === nid) ?? null : null;
      onSelectNode?.(rawNode);
    },
    [toggleMultiSelectedNode, clearMultiSelection, graph?.nodes, onSelectNode]
  );

  const handle3DContextMenuNode = useCallback((x: number, y: number, nodeId: string) => {
    const detail =
      effectiveDetailMapRef.current.get(nodeId) ??
      actionContextRef.current.parsedGraph.detailMap.get(nodeId);
    if (!detail) return;
    setContextMenu({
      x,
      y,
      nodeId: detail.id,
      nodeName: detail.displayName || detail.name,
      nodeKind: detail.kind,
    });
  }, []);

  const handle3DDoubleClickNode = useCallback((nid: string) => {
    setContextMenu(null);
    if (nid.startsWith('group:custom:')) {
      actionContextRef.current.toggleCustomGroupCollapse(nid.replace('group:custom:', ''));
      return;
    }
    if (nid.startsWith('group:kind:')) {
      actionContextRef.current.toggleTypeGrouping(nid.replace('group:kind:', '') as EntityKind);
      return;
    }
    const detail = actionContextRef.current.parsedGraph.detailMap.get(nid);
    if (detail?.primaryFilePath) {
      actionContextRef.current.onOpenFile?.(detail.primaryFilePath, detail.primaryLineStart);
      getVsCodeApi()?.postMessage({
        type: 'OPEN_FILE',
        filePath: detail.primaryFilePath,
        lineStart: detail.primaryLineStart,
      });
    }
  }, []);

  useEffect(() => {
    const cy = cyRef.current;
    if (!cy) return;

    const q = searchQuery.trim();
    if (!q) {
      cy.elements().removeClass('search-match dimmed');
      return;
    }

    cy.batch(() => {
      cy.elements().removeClass('search-match').addClass('dimmed');
      cy.nodes().forEach((n) => {
        const id = n.id();
        const detail = effectiveDetailMap.get(id);
        if (
          matchesSearchTokens(
            [detail?.displayName, detail?.name, id, detail?.kind, detail?.primaryFilePath],
            q
          )
        ) {
          n.removeClass('dimmed').addClass('search-match');
          n.connectedEdges().removeClass('dimmed');
        }
      });
    });
  }, [searchQuery, effectiveDetailMap, visibleNodes]);

  const handleZoomIn = () => {
    if (layoutName === 'mermaid' && mermaidRef.current) {
      mermaidRef.current.zoomIn();
      return;
    }
    const cy = cyRef.current;
    if (!cy) return;
    cy.zoom({
      level: Math.min(cy.maxZoom(), cy.zoom() * 1.25),
      renderedPosition: { x: cy.width() / 2, y: cy.height() / 2 },
    });
  };

  const handleZoomOut = () => {
    if (layoutName === 'mermaid' && mermaidRef.current) {
      mermaidRef.current.zoomOut();
      return;
    }
    const cy = cyRef.current;
    if (!cy) return;
    cy.zoom({
      level: Math.max(cy.minZoom(), cy.zoom() / 1.25),
      renderedPosition: { x: cy.width() / 2, y: cy.height() / 2 },
    });
  };

  const handleResetZoom = () => {
    if (layoutName === 'mermaid' && mermaidRef.current) {
      mermaidRef.current.resetZoom();
      return;
    }
    const cy = cyRef.current;
    if (!cy) return;
    cy.zoom({
      level: 1.0,
      renderedPosition: { x: cy.width() / 2, y: cy.height() / 2 },
    });
  };

  const handleFitView = () => {
    if (layoutName === 'mermaid' && mermaidRef.current) {
      mermaidRef.current.fitView();
      return;
    }
    const cy = cyRef.current;
    if (!cy) return;
    cy.resize();
    if (layoutName.startsWith('concentric') || concentricGuides.length > 0) {
      const nodeMargin = Math.max(88, Math.round(baseIconSize * 1.55));
      let maxNodeCoord = 0;
      cy.nodes().forEach((node) => {
        const p = node.position();
        const extent = Math.max(Math.abs(p.x), Math.abs(p.y)) + nodeMargin;
        if (extent > maxNodeCoord) maxNodeCoord = extent;
      });
      const fit = computeConcentricOrbitFit(
        concentricGuides,
        { width: cy.width(), height: cy.height() },
        {
          padding: 48,
          nodeMargin,
          extraHalfExtent: maxNodeCoord,
          minZoom: cy.minZoom(),
          maxZoom: Math.min(cy.maxZoom(), 1.4),
        }
      );
      if (fit) {
        cy.viewport(fit);
        return;
      }
    }
    cy.fit(undefined, 50);
  };

  return (
    <div
      className="domain-architecture-container"
      style={{ display: 'flex', flexDirection: 'column', width: '100%', height: '100%', position: 'relative', overflow: 'hidden' }}
    >
      {/* Loading Overlay */}
      {loading && (
        <div className="view-loading-overlay">
          <div className="view-loading-card">
            <div className="view-loading-spinner" />
            <div className="view-loading-content">
              <span className="view-loading-title">{hudTitle}</span>
              <span className="view-loading-subtitle">Loading graph data…</span>
            </div>
          </div>
        </div>
      )}

      {/* Docked Top Studio Bar (Identical to Architecture Map) */}
      <header className="domain-map-hud">
        <div className="domain-hud-brand">
          <span className="domain-hud-label">{hudLabel}</span>
          <span className="domain-hud-title">{hudTitle}</span>
        </div>

        <div className="domain-hud-content">
          <div className="domain-hud-row domain-hud-primary-row">
            <div className="domain-hud-controls-left">
              {headerControlsSlot}

              <LayoutSelectorPair
                layoutName={layoutName}
                onChangeLayout={handleLayoutChange}
                allowedLayouts={allowedLayouts}
                includeDomainSectors={false}
                includeNetworkExtras={false}
              />

              <div className="domain-hud-control-group" title="Viewport Controls">
                <button type="button" className="domain-hud-btn" onClick={handleZoomOut} title="Zoom Out">
                  −
                </button>
                <button
                  type="button"
                  className="domain-hud-btn zoom-level-btn"
                  onClick={handleResetZoom}
                  title="Reset Zoom to 100%"
                >
                  {Math.round(cyTransform.zoom * 100)}%
                </button>
                <button type="button" className="domain-hud-btn" onClick={handleZoomIn} title="Zoom In">
                  +
                </button>
                <button
                  type="button"
                  className="domain-hud-btn fit-btn"
                  onClick={handleFitView}
                  title="Fit to Screen"
                  style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}
                >
                  <MaximizeFitIcon size={12} />
                  <span>Fit</span>
                </button>
                {layoutName !== 'mermaid' && (
                  <div className="domain-hud-air-group">
                    <div className="domain-hud-slider-pill is-air" title="Adjust overall node & label breathing room (click value to reset)">
                      <label htmlFor={`ce-ugm-air-${storagePrefix}`}>Air</label>
                      <input
                        id={`ce-ugm-air-${storagePrefix}`}
                        type="range"
                        min="0.10"
                        max="3.00"
                        step="0.05"
                        value={airFactor}
                        onChange={(e) => {
                          const v = Math.max(0.1, Math.min(3.0, Math.round(parseFloat(e.target.value) * 20) / 20));
                          setAirFactor(v);
                          writeStored('air_v2', v.toFixed(2));
                          if (!layoutName.startsWith('concentric') && layoutName !== 'orbital-3d') {
                            handleSpacingChange(v);
                          }
                        }}
                      />
                      <button
                        type="button"
                        className="pill-val"
                        onClick={() => {
                          setAirFactor(1.0);
                          writeStored('air_v2', '1.00');
                          if (!layoutName.startsWith('concentric') && layoutName !== 'orbital-3d') {
                            handleSpacingChange(1.0);
                          }
                        }}
                        title="Reset Air to 1.00×"
                      >
                        {airFactor.toFixed(2)}×
                      </button>
                    </div>
                    {(layoutName.startsWith('concentric') || layoutName === 'orbital-3d') && (
                      <div className="domain-hud-slider-pill is-gap" title="Adjust radial distance between concentric orbits (click value to reset)">
                        <label htmlFor={`ce-ugm-gap-${storagePrefix}`}>Gap</label>
                        <input
                          id={`ce-ugm-gap-${storagePrefix}`}
                          type="range"
                          min="0.60"
                          max="2.00"
                          step="0.05"
                          value={orbitGapFactor}
                          onChange={(e) => {
                            const v = Math.max(0.6, Math.min(2.0, Math.round(parseFloat(e.target.value) * 20) / 20));
                            setOrbitGapFactor(v);
                            writeStored('orbitGap_v2', v.toFixed(2));
                          }}
                        />
                        <button
                          type="button"
                          className="pill-val"
                          onClick={() => {
                            setOrbitGapFactor(1.0);
                            writeStored('orbitGap_v2', '1.00');
                          }}
                          title="Reset Orbit Gap to 1.00×"
                        >
                          {orbitGapFactor.toFixed(2)}×
                        </button>
                      </div>
                    )}
                  </div>
                )}
                {layoutName === 'mermaid' && (
                  <>
                    <button
                      type="button"
                      className="domain-hud-btn"
                      onClick={() => setMermaidDirection((d) => (d === 'TD' ? 'LR' : 'TD'))}
                      title={`Switch Mermaid flow direction (current: ${mermaidDirection})`}
                      style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}
                    >
                      {mermaidDirection === 'TD' ? <ArrowDownIcon size={12} /> : <ArrowRightIcon size={12} />}
                      <span>{mermaidDirection}</span>
                    </button>
                    <button
                      type="button"
                      className={`domain-hud-btn${mermaidShowCode ? ' active' : ''}`}
                      onClick={() => setMermaidShowCode((v) => !v)}
                      title="Toggle between Mermaid SVG diagram and Markdown source"
                      style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}
                    >
                      {!mermaidShowCode && <CodeBracesIcon size={12} />}
                      <span>{mermaidShowCode ? 'Diagram' : 'Code'}</span>
                    </button>
                    <button
                      type="button"
                      className={`domain-hud-btn${mermaidCopied ? ' active' : ''}`}
                      onClick={() => mermaidRef.current?.copyCode()}
                      title="Copy Mermaid Markdown source to clipboard"
                      style={{
                        display: 'inline-flex',
                        alignItems: 'center',
                        gap: 4,
                        ...(mermaidCopied ? { color: '#34d399' } : {}),
                      }}
                    >
                      {mermaidCopied ? <CheckIcon size={12} /> : <CopyIcon size={12} />}
                      <span>{mermaidCopied ? 'Copied' : 'Copy'}</span>
                    </button>
                  </>
                )}
                {onRefresh && (
                  <button
                    type="button"
                    className="domain-hud-btn refresh-btn"
                    onClick={onRefresh}
                    title="Reload Graph"
                    style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}
                  >
                    <RefreshCwIcon size={12} />
                    <span>Refresh</span>
                  </button>
                )}
              </div>
            </div>

            <div className="domain-hud-controls-right">
              <div className="domain-hud-search">
                <input
                  type="text"
                  className="domain-search-input"
                  placeholder="Search nodes..."
                  value={searchQuery}
                  style={{
                    paddingRight:
                      searchMatchCount !== null && searchQuery
                        ? 54
                        : searchMatchCount !== null || searchQuery
                        ? 28
                        : 8,
                  }}
                  onChange={(e) => setSearchQuery(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') {
                      const matches = cyRef.current?.nodes('.search-match');
                      if (matches && matches.length > 0) {
                        cyRef.current?.animate({ fit: { eles: matches, padding: 80 }, duration: 350 });
                      }
                    }
                  }}
                />
                {searchMatchCount !== null && (
                  <span
                    className={`domain-search-count ${searchMatchCount === 0 ? 'is-zero' : ''}`}
                    title={
                      searchMatchCount === 0
                        ? 'No matches found'
                        : `${searchMatchCount} matching entities (Press Enter to focus)`
                    }
                    onClick={() => {
                      const matches = cyRef.current?.nodes('.search-match');
                      if (matches && matches.length > 0) {
                        cyRef.current?.animate({ fit: { eles: matches, padding: 80 }, duration: 350 });
                      }
                    }}
                  >
                    {searchMatchCount}
                  </span>
                )}
                {searchQuery && (
                  <button
                    type="button"
                    className="domain-search-clear"
                    onClick={() => setSearchQuery('')}
                    title="Clear search"
                  >
                    ✕
                  </button>
                )}
              </div>

              <button
                type="button"
                className="domain-hud-btn sidebar-toggle-btn"
                onClick={() => {
                  getVsCodeApi()?.postMessage({ type: 'FOCUS_INSPECTOR_VIEW', preserveFocus: false });
                  try {
                    getVsCodeApi()?.postMessage({
                      type: 'SYNC_INSPECTOR_STATE',
                      state: buildInspectorSyncedState(),
                    });
                  } catch {
                    // ignored: transient postMessage error
                  }
                }}
                title="Open Graph Inspector & Controls in Secondary Side Bar (Info, Orbits, Visibility, Settings)"
              >
                <span className="btn-icon" style={{ display: 'inline-flex', alignItems: 'center' }}><GroupGridIcon size={12} /></span>
                <span className="btn-text">Inspector</span>
                {hiddenCount > 0 && (
                  <span
                    style={{
                      fontSize: '9.5px',
                      marginLeft: 4,
                      background: 'rgba(239, 68, 68, 0.35)',
                      padding: '1px 5px',
                      borderRadius: '10px',
                    }}
                  >
                    {hiddenCount}
                  </span>
                )}
              </button>
            </div>
          </div>
        </div>
      </header>

      {/* Main Canvas Area */}
      <div
        className="domain-cytoscape-wrapper"
        style={{
          display: 'flex',
          flexDirection: 'column',
          width: '100%',
          height: '100%',
          flex: 1,
          position: 'relative',
          overflow: 'hidden',
        }}
      >
        {sizeGuard.isGuarded ? (
          <GraphTooLargeGuard
            guard={sizeGuard}
            viewTitle={hudTitle}
            scopeOptions={scopeOptions}
            scopeLabel={scopeLabel}
            onSelectScope={onSelectScope}
            onOpenNodeGrid={onOpenNodeGrid}
            onLoadAnyway={handleGuardLoadAnyway}
          />
        ) : layoutName === 'mermaid' ? (
          <DomainMermaidView
            ref={mermaidRef}
            direction={mermaidDirection}
            showRawCode={mermaidShowCode}
            onZoomChange={(z) => setCyTransform((prev) => ({ ...prev, zoom: z }))}
            onCopiedChange={setMermaidCopied}
            nodes={visibleNodes.map((n) => effectiveDetailMap.get(n.data.id as string)!).filter(Boolean)}
            edges={visibleEdges.map((e) => ({
              source: e.data.source,
              target: e.data.target,
              category: e.data.category,
              count: e.data.count || 1,
              label: e.data.label,
            }))}
            selectedNodeId={selectedNodeId ?? undefined}
            onSelectNode={(nodeId) => {
              setSelectedNodeId(nodeId);
              setSelectedEdgeId(null);
            }}
            title={hudTitle}
          />
        ) : layoutName === 'orbital-3d' ? (
          <UniversalGraph3DCanvas
            nodes={orbital3DNodes}
            edges={orbital3DEdges}
            orbits={orbital3DOrbits}
            selectedNodeId={selectedNodeId}
            multiSelectedNodeIds={multiSelectedNodeIds}
            searchMatchNodeIds={searchMatchNodeIds}
            fontSize={fontSize}
            onSelectNode={handle3DSelectNode}
            onContextMenuNode={handle3DContextMenuNode}
            onDoubleClickNode={handle3DDoubleClickNode}
            detailMap={effectiveDetailMap}
          />
        ) : (
          <>
            {((layoutName.startsWith('concentric') && concentricGuides.length > 0) ||
              (layoutName === 'swimlanes' && swimlaneGuides.length > 0)) && (
              <svg
                className="domain-layout-overlay"
                style={{
                  position: 'absolute',
                  inset: 0,
                  width: '100%',
                  height: '100%',
                  pointerEvents: 'none',
                  zIndex: 0,
                }}
              >
                <g transform={`translate(${cyTransform.pan.x}, ${cyTransform.pan.y}) scale(${cyTransform.zoom})`}>
                  {layoutName.startsWith('concentric') &&
                    concentricGuides.map((g, idx) => {
                      if (hiddenOrbitTiers.has(g.levelIndex)) return null;
                      const zoomFactor = Math.max(0.75, Math.min(1.35, 1 / cyTransform.zoom));
                      const strokeW = Math.max(1, Math.min(3, 1.5 / cyTransform.zoom));
                      const dashPattern = `${Math.round(8 / cyTransform.zoom)} ${Math.round(6 / cyTransform.zoom)}`;
                      const guideFontSize = Math.min(21, Math.max(13.5, 16.5 * zoomFactor));
                      const shortLabel = g.shortLabel || (g.label.includes(':') ? g.label.split(':')[0] : g.label);
                      const labelText = `${shortLabel}: ${g.title} (${g.count})`;
                      const textWidth = labelText.length * guideFontSize * 0.56;
                      const hPad = Math.max(10, Math.min(18, 13 * zoomFactor));
                      const badgeWidth = textWidth + hPad * 2;
                      const badgeHeight = Math.max(26, Math.min(40, 32 * zoomFactor));
                      const badgeY = -g.radius - badgeHeight - Math.min(10, 6 * zoomFactor);

                      return (
                        <g key={idx}>
                          <circle
                            cx={0}
                            cy={0}
                            r={g.radius}
                            fill="none"
                            stroke="rgba(56, 189, 248, 0.22)"
                            strokeWidth={strokeW}
                            strokeDasharray={dashPattern}
                          />
                          <rect
                            x={-badgeWidth / 2}
                            y={badgeY}
                            width={badgeWidth}
                            height={badgeHeight}
                            rx={Math.min(6, 4 * zoomFactor)}
                            fill="#0d1320"
                            stroke="rgba(56, 189, 248, 0.35)"
                            strokeWidth={strokeW}
                          />
                          <text
                            x={0}
                            y={badgeY + badgeHeight / 2}
                            fill="#93c5fd"
                            fontFamily='system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif'
                            fontSize={`${guideFontSize.toFixed(1)}px`}
                            fontWeight="400"
                            textAnchor="middle"
                            dominantBaseline="central"
                          >
                            <title>{labelText}</title>
                            {labelText}
                          </text>
                        </g>
                      );
                    })}
                  {layoutName === 'swimlanes' && (
                    <UniversalGraphSwimlaneGuides swimlaneGuides={swimlaneGuides} zoom={cyTransform.zoom} />
                  )}
                </g>
              </svg>
            )}
          </>
        )}
        <div
          ref={containerRef}
          className="domain-cytoscape-container"
          style={{
            display:
              sizeGuard.isGuarded || layoutName === 'mermaid' || layoutName === 'orbital-3d'
                ? 'none'
                : 'block',
          }}
        />
        <UniversalGraphGroupingOverlays
          multiSelectedNodeIds={multiSelectedNodeIds}
          floatingGroupName={floatingGroupName}
          setFloatingGroupName={setFloatingGroupName}
          createCustomGroup={createCustomGroup}
          clearMultiSelection={clearMultiSelection}
          contextMenu={contextMenu}
          setContextMenu={setContextMenu}
          isAddGroupSubmenuOpen={isAddGroupSubmenuOpen}
          setIsAddGroupSubmenuOpen={setIsAddGroupSubmenuOpen}
          customGroups={customGroups}
          addNodesToCustomGroup={addNodesToCustomGroup}
          deleteCustomGroup={deleteCustomGroup}
          toggleTypeGrouping={toggleTypeGrouping}
          setSelectedNodeId={setSelectedNodeId}
          getDownstreamNodeIds={getDownstreamNodeIds}
          hideNode={hideNode}
          hideDownstreamNodes={hideDownstreamNodes}
          hideAllOfKind={hideAllOfKind}
        />
      </div>

      {/* Error Banner */}
      {error && !loading && (
        <div
          style={{
            position: 'absolute',
            top: 56,
            left: 16,
            right: 16,
            padding: '8px 12px',
            background: 'rgba(239, 68, 68, 0.85)',
            color: '#fff',
            borderRadius: 4,
            zIndex: 90,
            fontSize: 12,
          }}
        >
          {error}
        </div>
      )}
    </div>
  );
};
