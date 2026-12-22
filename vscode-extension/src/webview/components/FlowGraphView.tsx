import React, { useEffect, useMemo, useState, useCallback } from 'react';
import {
  ReactFlow,
  Background,
  Controls,
  MiniMap,
  useNodesState,
  useEdgesState,
  useReactFlow,
  ReactFlowProvider,
  Node,
  Edge,
} from '@xyflow/react';
import { GraphNode } from '../../../../proto/types';
import { ProjectCardNode, ProjectCardData, ProjectCardProtocolRow } from './ProjectCardNode';
import { EdgeCategory, getEdgeVisuals } from './flowEdgeRenderer';
import {
  FlowInspectorSyncedState,
  FlowInspectorAction,
  FlowInspectorConnectionRef,
} from './inspector/inspectorContext';
import { useInspectorSync, focusInspectorSidebar } from './inspector/useInspectorSync';
import { GitBranchIcon } from './Icons';

export interface FlowEdgeTypeDef {
  id: EdgeCategory;
  label: string;
}

export interface FlowGraphEdgeInput {
  id: string;
  source: string;
  target: string;
  category: EdgeCategory;
  label?: string;
}

export interface FlowScopeGroup {
  id: string;
  label: string;
  sublabel?: string;
  badge?: string;
  filePath?: string;
  previewTags?: string[];
  nodeIds: Set<string>;
}

export interface FlowCardSpec {
  badgeLabel: string;
  badgeColor: string;
  secondaryBadge?: string;
  isCenter?: boolean;
  rows: ProjectCardProtocolRow[];
}

export interface FlowGraphViewProps {
  hudLabel: string;
  groupsLabel?: string;
  overviewIcon?: string;
  emptyTitle: string;
  emptyDescription: string;
  loading?: boolean;
  error?: string | null;
  nodes: GraphNode[];
  edges: FlowGraphEdgeInput[];
  edgeTypes: FlowEdgeTypeDef[];
  groups?: FlowScopeGroup[];
  selectedGroupId?: string;
  onSelectGroup?: (groupId: string) => void;
  buildCardSpec: (
    node: GraphNode,
    counts: { inByCat: Record<EdgeCategory, number>; outByCat: Record<EdgeCategory, number> }
  ) => FlowCardSpec;
  defaultExpanded?: boolean;
  allowTransitiveReduction?: boolean;
  defaultHideTransitive?: boolean;
  onOpenFile?: (filePath: string, lineStart?: number) => void;
  onSelectNode?: (node: GraphNode | null) => void;
  onRefresh?: () => void;
}

const nodeTypes = {
  projectCard: ProjectCardNode as any,
};

function reduceTransitiveEdges(edges: FlowGraphEdgeInput[]): FlowGraphEdgeInput[] {
  // Guard O(E * (V + E)) BFS transitive reduction on large dense graphs
  if (edges.length > 300) return edges;
  const adj = new Map<string, string[]>();
  for (const e of edges) {
    if (!adj.has(e.source)) adj.set(e.source, []);
    adj.get(e.source)!.push(e.target);
  }
  const reachableViaOther = (src: string, dst: string): boolean => {
    const queue = (adj.get(src) || []).filter((n) => n !== dst);
    const seen = new Set<string>(queue);
    while (queue.length > 0) {
      const cur = queue.shift()!;
      if (cur === dst) return true;
      for (const nxt of adj.get(cur) || []) {
        if (!seen.has(nxt)) {
          seen.add(nxt);
          queue.push(nxt);
        }
      }
    }
    return false;
  };
  return edges.filter((e) => !reachableViaOther(e.source, e.target));
}

function computeChainHighlight(
  edges: FlowGraphEdgeInput[],
  focusId: string | null
): Set<string> | null {
  if (!focusId) return null;
  const set = new Set<string>([focusId]);
  const upQ = [focusId];
  while (upQ.length) {
    const cur = upQ.shift()!;
    for (const e of edges) {
      if (e.target === cur && !set.has(e.source)) {
        set.add(e.source);
        upQ.push(e.source);
      }
    }
  }
  const dnQ = [focusId];
  while (dnQ.length) {
    const cur = dnQ.shift()!;
    for (const e of edges) {
      if (e.source === cur && !set.has(e.target)) {
        set.add(e.target);
        dnQ.push(e.target);
      }
    }
  }
  return set;
}

/**
 * Exact same Longest-Path Topological Column Layout used in `ProjectFlowView`:
 * - DFS cycle-breaking feedback arc set
 * - Longest-path rank pushing dependencies right (`rank(v) >= rank(u) + 1`)
 * - Forward + backward barycenter ordering inside each column
 * - Uniform column step (`colStep = 340`, `colGap = 24`) vertically centered around `maxCenterY`
 */
function computeFlowColumnPositions(
  nodes: GraphNode[],
  edges: FlowGraphEdgeInput[],
  getNodeHeight: (node: GraphNode) => number
): { positions: Map<string, { x: number; y: number }>; ranks: Map<string, number> } {
  const adjOut = new Map<string, string[]>();
  const adjIn = new Map<string, string[]>();
  for (const n of nodes) {
    adjOut.set(n.id, []);
    adjIn.set(n.id, []);
  }
  for (const e of edges) {
    if (adjOut.has(e.source) && adjIn.has(e.target)) {
      adjOut.get(e.source)!.push(e.target);
      adjIn.get(e.target)!.push(e.source);
    }
  }

  // Step 1: Cycle detection (DFS back-edges)
  const backEdges = new Set<string>();
  const dfsState = new Map<string, number>();
  const dfs = (uId: string) => {
    dfsState.set(uId, 1);
    for (const vId of adjOut.get(uId) || []) {
      const st = dfsState.get(vId) || 0;
      if (st === 1) backEdges.add(`${uId}->${vId}`);
      else if (st === 0) dfs(vId);
    }
    dfsState.set(uId, 2);
  };
  for (const n of nodes) {
    if ((adjIn.get(n.id) || []).length === 0 && (dfsState.get(n.id) || 0) === 0) dfs(n.id);
  }
  for (const n of nodes) {
    if ((dfsState.get(n.id) || 0) === 0) dfs(n.id);
  }

  // Step 2: Longest-path layering
  const rankMap = new Map<string, number>();
  for (const n of nodes) rankMap.set(n.id, 0);
  const maxPasses = Math.max(1, nodes.length);
  for (let pass = 0; pass < maxPasses; pass++) {
    let changed = false;
    for (const e of edges) {
      if (backEdges.has(`${e.source}->${e.target}`)) continue;
      const uRank = rankMap.get(e.source) ?? 0;
      const vRank = rankMap.get(e.target) ?? 0;
      if (vRank < uRank + 1) {
        rankMap.set(e.target, uRank + 1);
        changed = true;
      }
    }
    if (!changed) break;
  }

  // Step 3: Dense rank normalization
  const uniqueRanks = Array.from(new Set(nodes.map((n) => rankMap.get(n.id) ?? 0))).sort((a, b) => a - b);
  const denseMap = new Map<number, number>();
  uniqueRanks.forEach((r, idx) => denseMap.set(r, idx));
  const levelNodesMap = new Map<number, GraphNode[]>();
  for (const n of nodes) {
    const dense = denseMap.get(rankMap.get(n.id) ?? 0) ?? 0;
    rankMap.set(n.id, dense);
    const list = levelNodesMap.get(dense) || [];
    list.push(n);
    levelNodesMap.set(dense, list);
  }

  // Step 4: Forward & backward barycenter vertical ordering
  const sortedLevels = Array.from(levelNodesMap.keys()).sort((a, b) => a - b);
  for (let c = 1; c < sortedLevels.length; c++) {
    const lvl = sortedLevels[c];
    const list = levelNodesMap.get(lvl) || [];
    if (list.length <= 1) continue;
    const prevList = levelNodesMap.get(sortedLevels[c - 1]) || [];
    const prevPos = new Map<string, number>();
    prevList.forEach((n, idx) => prevPos.set(n.id, idx));
    const bary = new Map<string, number>();
    for (const node of list) {
      let sum = 0;
      let count = 0;
      for (const inId of adjIn.get(node.id) || []) {
        if (prevPos.has(inId)) {
          sum += prevPos.get(inId)!;
          count++;
        }
      }
      bary.set(node.id, count > 0 ? sum / count : 999);
    }
    list.sort((a, b) => (bary.get(a.id) ?? 999) - (bary.get(b.id) ?? 999) || (a.displayName || a.name).localeCompare(b.displayName || b.name));
  }
  for (let c = sortedLevels.length - 2; c >= 0; c--) {
    const lvl = sortedLevels[c];
    const list = levelNodesMap.get(lvl) || [];
    if (list.length <= 1) continue;
    const nextList = levelNodesMap.get(sortedLevels[c + 1]) || [];
    const nextPos = new Map<string, number>();
    nextList.forEach((n, idx) => nextPos.set(n.id, idx));
    const bary = new Map<string, number>();
    for (const node of list) {
      let sum = 0;
      let count = 0;
      for (const outId of adjOut.get(node.id) || []) {
        if (nextPos.has(outId)) {
          sum += nextPos.get(outId)!;
          count++;
        }
      }
      bary.set(node.id, count > 0 ? sum / count : 999);
    }
    list.sort((a, b) => (bary.get(a.id) ?? 999) - (bary.get(b.id) ?? 999) || (a.displayName || a.name).localeCompare(b.displayName || b.name));
  }

  // Step 5: Exact ProjectFlowView column coordinates (colStep = 340, colGap = 24)
  const colStep = 340;
  const colGap = 24;
  let maxColHeight = 60;
  for (const list of levelNodesMap.values()) {
    const h = list.reduce((sum, n) => sum + getNodeHeight(n), 0) + Math.max(0, list.length - 1) * colGap;
    if (h > maxColHeight) maxColHeight = h;
  }
  const maxCenterY = Math.max(60, maxColHeight / 2);

  const positions = new Map<string, { x: number; y: number }>();
  sortedLevels.forEach((lvl, colIdx) => {
    const list = levelNodesMap.get(lvl) || [];
    const colX = 60 + colIdx * colStep;
    const heights = list.map((n) => getNodeHeight(n));
    const colTotalHeight = heights.reduce((sum, h) => sum + h, 0) + Math.max(0, list.length - 1) * colGap;
    let currentY = Math.max(60, maxCenterY - colTotalHeight / 2);
    list.forEach((n, i) => {
      positions.set(n.id, { x: colX, y: currentY });
      currentY += heights[i] + colGap;
    });
  });

  return { positions, ranks: rankMap };
}

function sourceHandleForCategory(category: EdgeCategory, expanded: boolean): string {
  if (!expanded) return 'source-default';
  if (category === 'service_call') return 'source-calls';
  if (category === 'database') return 'source-db';
  if (category === 'messaging') return 'source-events';
  return 'source-libs';
}

function targetHandleForCategory(category: EdgeCategory, expanded: boolean): string {
  if (!expanded) return 'target-default';
  if (category === 'service_call') return 'target-calls';
  if (category === 'messaging') return 'target-events';
  if (category === 'library') return 'target-libs';
  return 'target-default';
}

interface FlowCanvasInnerProps {
  hudLabel: string;
  hudTitle: string;
  groupsLabel: string;
  overviewIcon: string;
  activeFilePath?: string;
  nodes: GraphNode[];
  edges: FlowGraphEdgeInput[];
  edgeTypes: FlowEdgeTypeDef[];
  groups?: FlowScopeGroup[];
  selectedGroupId?: string;
  onSelectGroup?: (groupId: string) => void;
  buildCardSpec: FlowGraphViewProps['buildCardSpec'];
  defaultExpanded: boolean;
  allowTransitiveReduction: boolean;
  defaultHideTransitive: boolean;
  hasCatalog: boolean;
  onOpenCatalog?: () => void;
  onOpenFile?: (filePath: string, lineStart?: number) => void;
  onSelectNode?: (node: GraphNode | null) => void;
  onRefresh?: () => void;
  fitKey: string;
}

const FlowCanvasInner: React.FC<FlowCanvasInnerProps> = ({
  hudLabel,
  hudTitle,
  groupsLabel,
  overviewIcon,
  activeFilePath,
  nodes: rawNodes,
  edges: rawEdges,
  edgeTypes,
  groups,
  selectedGroupId,
  onSelectGroup,
  buildCardSpec,
  defaultExpanded,
  allowTransitiveReduction,
  defaultHideTransitive,
  hasCatalog,
  onOpenCatalog,
  onOpenFile,
  onSelectNode,
  onRefresh,
  fitKey,
}) => {
  const [rfNodes, setRfNodes, onNodesChange] = useNodesState<Node>([]);
  const [rfEdges, setRfEdges, onEdgesChange] = useEdgesState<Edge>([]);
  const { fitView } = useReactFlow();

  const [isLegendOpen, setIsLegendOpen] = useState(true);
  const [hideTransitive, setHideTransitive] = useState(defaultHideTransitive);
  const [visibleEdgeTypes, setVisibleEdgeTypes] = useState<Record<EdgeCategory, boolean>>({
    library: true,
    service_call: true,
    database: true,
    messaging: true,
  });
  const [expandedCards, setExpandedCards] = useState<Set<string>>(() =>
    defaultExpanded ? new Set(rawNodes.map((n) => n.id)) : new Set()
  );
  const [pinnedId, setPinnedId] = useState<string | null>(null);

  useEffect(() => {
    setExpandedCards(defaultExpanded ? new Set(rawNodes.map((n) => n.id)) : new Set());
    setPinnedId(null);
  }, [fitKey, defaultExpanded, rawNodes]);

  const handleToggleCardExpand = useCallback((_name: string, id?: string) => {
    if (!id) return;
    setExpandedCards((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }, []);

  const handleFocusProject = useCallback((name: string) => {
    const matched = rawNodes.find((n) => n.name === name || n.id === name);
    if (!matched) return;
    setPinnedId((prev) => (prev === matched.id ? null : matched.id));
  }, [rawNodes]);

  const filteredEdges = useMemo(() => {
    const byType = rawEdges.filter((e) => visibleEdgeTypes[e.category] !== false);
    return allowTransitiveReduction && hideTransitive ? reduceTransitiveEdges(byType) : byType;
  }, [rawEdges, visibleEdgeTypes, allowTransitiveReduction, hideTransitive]);

  const countsByNode = useMemo(() => {
    const map = new Map<
      string,
      { inByCat: Record<EdgeCategory, number>; outByCat: Record<EdgeCategory, number> }
    >();
    const ensure = (id: string) => {
      let c = map.get(id);
      if (!c) {
        c = {
          inByCat: { library: 0, service_call: 0, database: 0, messaging: 0 },
          outByCat: { library: 0, service_call: 0, database: 0, messaging: 0 },
        };
        map.set(id, c);
      }
      return c;
    };
    for (const e of filteredEdges) {
      ensure(e.source).outByCat[e.category] += 1;
      ensure(e.target).inByCat[e.category] += 1;
    }
    return map;
  }, [filteredEdges]);

  const cardSpecs = useMemo(() => {
    const map = new Map<string, FlowCardSpec>();
    for (const n of rawNodes) {
      const counts = countsByNode.get(n.id) || {
        inByCat: { library: 0, service_call: 0, database: 0, messaging: 0 },
        outByCat: { library: 0, service_call: 0, database: 0, messaging: 0 },
      };
      map.set(n.id, buildCardSpec(n, counts));
    }
    return map;
  }, [rawNodes, countsByNode, buildCardSpec]);

  const { positions, ranks } = useMemo(() => {
    const getNodeHeight = (node: GraphNode) => {
      const isExp = expandedCards.has(node.id);
      const spec = cardSpecs.get(node.id);
      const visibleRowCount = (spec?.rows || []).filter(
        (r) => visibleEdgeTypes[r.categoryType] !== false
      ).length;
      if (!isExp || visibleRowCount === 0) return 62;
      return 62 + 14 + visibleRowCount * 24;
    };
    return computeFlowColumnPositions(rawNodes, filteredEdges, getNodeHeight);
  }, [rawNodes, filteredEdges, expandedCards, cardSpecs, visibleEdgeTypes]);

  const focusId = pinnedId;
  const highlightSet = useMemo(
    () => computeChainHighlight(filteredEdges, focusId),
    [filteredEdges, focusId]
  );

  // Build contextual Flow Inspector state synced to VS Code Graph Inspector sidebar
  const inspectorState = useMemo<FlowInspectorSyncedState>(() => {
    const nodeById = new Map(rawNodes.map((n) => [n.id, n]));
    const selNode = pinnedId ? nodeById.get(pinnedId) || null : null;
    const selSpec = selNode ? cardSpecs.get(selNode.id) : undefined;

    const toConnRef = (nodeId: string, relationLabel: string): FlowInspectorConnectionRef | null => {
      const n = nodeById.get(nodeId);
      if (!n) return null;
      const sp = cardSpecs.get(nodeId);
      return {
        id: n.id,
        name: (n as any).displayName || n.name || n.id,
        badgeLabel: sp?.badgeLabel || n.kind || 'Node',
        badgeColor: sp?.badgeColor || '#38bdf8',
        relationLabel,
      };
    };

    const upstream: FlowInspectorConnectionRef[] = [];
    const downstream: FlowInspectorConnectionRef[] = [];
    if (selNode) {
      for (const e of filteredEdges) {
        if (e.target === selNode.id) {
          const ref = toConnRef(e.source, e.label || e.category);
          if (ref) upstream.push(ref);
        } else if (e.source === selNode.id) {
          const ref = toConnRef(e.target, e.label || e.category);
          if (ref) downstream.push(ref);
        }
      }
    }

    const selProps: Array<{ key: string; value: string }> = [];
    if (selNode?.properties) {
      for (const [k, v] of Object.entries(selNode.properties)) {
        if (v === undefined || v === null || v === '') continue;
        if (k === 'file_path' || k === 'name') continue;
        const str = typeof v === 'string' ? v : JSON.stringify(v);
        if (str.length <= 160) {
          selProps.push({ key: k, value: str });
        }
      }
    }

    const stageCount = new Set(Array.from(ranks.values())).size;
    return {
      contextKind: 'flow',
      hudLabel,
      hudTitle,
      groupsLabel,
      overview: {
        title: hudTitle,
        subtitle: activeFilePath || hudLabel,
        icon: overviewIcon,
        metrics: [
          { label: 'Nodes', value: rawNodes.length, color: '#38bdf8' },
          { label: 'Edges', value: filteredEdges.length, color: '#a78bfa' },
          { label: 'Stages', value: stageCount, color: '#34d399' },
          ...(groups && groups.length > 0
            ? [{ label: groupsLabel, value: groups.length, color: '#fbbf24' }]
            : []),
        ],
      },
      selectedNode: selNode
        ? {
            id: selNode.id,
            name: (selNode as any).displayName || selNode.name || selNode.id,
            kind: selNode.kind || 'Node',
            badgeLabel: selSpec?.badgeLabel || selNode.kind || 'Node',
            badgeColor: selSpec?.badgeColor || '#38bdf8',
            secondaryBadge: selSpec?.secondaryBadge,
            filePath: selNode.filePath,
            lineStart: selNode.lineStart,
            properties: selProps,
          }
        : null,
      upstream,
      downstream,
      groups: (groups || []).map((g) => ({
        id: g.id,
        label: g.label,
        sublabel: g.sublabel,
        badge: g.badge,
        active: g.id === selectedGroupId,
      })),
      filters: edgeTypes.map((et) => ({
        id: et.id,
        label: et.label,
        color: getEdgeVisuals(et.id).stroke,
        active: visibleEdgeTypes[et.id] !== false,
      })),
      allowTransitiveReduction,
      hideTransitive,
      allCardsExpanded: rawNodes.length > 0 && expandedCards.size >= rawNodes.length,
    };
  }, [
    rawNodes,
    pinnedId,
    cardSpecs,
    filteredEdges,
    ranks,
    hudLabel,
    hudTitle,
    groupsLabel,
    overviewIcon,
    activeFilePath,
    groups,
    selectedGroupId,
    edgeTypes,
    visibleEdgeTypes,
    allowTransitiveReduction,
    hideTransitive,
    expandedCards.size,
  ]);

  const handleInspectorAction = useCallback(
    (action: FlowInspectorAction) => {
      switch (action.type) {
        case 'FLOW_SELECT_NODE':
          setPinnedId(action.nodeId);
          break;
        case 'FLOW_SELECT_GROUP':
          onSelectGroup?.(action.groupId);
          break;
        case 'FLOW_TOGGLE_EDGE_TYPE':
          setVisibleEdgeTypes((prev) => ({
            ...prev,
            [action.category]: prev[action.category] === false,
          }));
          break;
        case 'FLOW_TOGGLE_TRANSITIVE':
          setHideTransitive((v) => !v);
          break;
        case 'FLOW_SET_ALL_EXPANDED':
          setExpandedCards(action.expanded ? new Set(rawNodes.map((n) => n.id)) : new Set());
          break;
        case 'FLOW_OPEN_FILE':
          onOpenFile?.(action.filePath, action.lineStart);
          break;
        case 'FLOW_FIT_VIEW':
          fitView({ padding: 0.25, duration: 250 });
          break;
        case 'FLOW_REFRESH':
          onRefresh?.();
          break;
      }
    },
    [onSelectGroup, rawNodes, onOpenFile, fitView, onRefresh]
  );

  useInspectorSync(inspectorState, handleInspectorAction);

  useEffect(() => {
    const nextNodes: Node[] = rawNodes.map((n) => {
      const pos = positions.get(n.id) || { x: 60, y: 60 };
      const spec = cardSpecs.get(n.id);
      const isExpanded = expandedCards.has(n.id);
      const isHighlighted = focusId === n.id;
      const isDimmed = Boolean(highlightSet && !highlightSet.has(n.id));
      const data: ProjectCardData = {
        graphNode: n,
        level: ranks.get(n.id) ?? 0,
        isCenter: Boolean(spec?.isCenter),
        isExpanded,
        onToggleExpand: handleToggleCardExpand,
        onFocusProject: handleFocusProject,
        onOpenFile,
        onSelectNode: (node) => {
          setPinnedId((prev) => (prev === node.id ? null : node.id));
          onSelectNode?.(node);
        },
        isSelected: pinnedId === n.id,
        visibleEdgeTypes,
        customBadgeLabel: spec?.badgeLabel,
        customBadgeColor: spec?.badgeColor,
        customSecondaryBadge: spec?.secondaryBadge,
        customCommRows: spec?.rows,
        isDimmed,
        isHighlighted,
      };
      return {
        id: n.id,
        type: 'projectCard',
        position: pos,
        data: data as unknown as Record<string, unknown>,
      };
    });

    const nextEdges: Edge[] = filteredEdges.map((e) => {
      const visuals = getEdgeVisuals(e.category);
      const isSrcExpanded = expandedCards.has(e.source);
      const isTgtExpanded = expandedCards.has(e.target);
      const isActive = !highlightSet || (highlightSet.has(e.source) && highlightSet.has(e.target));

      return {
        id: e.id,
        source: e.source,
        target: e.target,
        sourceHandle: sourceHandleForCategory(e.category, isSrcExpanded),
        targetHandle: targetHandleForCategory(e.category, isTgtExpanded),
        type: 'bezier',
        animated: Boolean(highlightSet && isActive),
        className: visuals.className,
        style: {
          stroke: visuals.stroke,
          strokeWidth: highlightSet && isActive ? 2 : visuals.strokeWidth,
          strokeDasharray: visuals.strokeDasharray,
          opacity: isActive ? 1 : 0.14,
        },
        markerEnd: {
          type: visuals.markerType,
          color: visuals.markerColor,
          width: visuals.markerWidth,
          height: visuals.markerHeight,
          strokeWidth: visuals.markerStrokeWidth,
        },
      };
    });

    setRfNodes(nextNodes);
    setRfEdges(nextEdges);
  }, [
    rawNodes,
    positions,
    ranks,
    cardSpecs,
    expandedCards,
    filteredEdges,
    visibleEdgeTypes,
    focusId,
    pinnedId,
    highlightSet,
    handleToggleCardExpand,
    handleFocusProject,
    onOpenFile,
    onSelectNode,
    setRfNodes,
    setRfEdges,
  ]);

  useEffect(() => {
    const t = setTimeout(() => {
      fitView({ padding: 0.25, duration: 280 });
    }, 50);
    return () => clearTimeout(t);
  }, [fitKey, hideTransitive, fitView]);

  return (
    <div className="flow-canvas-container">
      {/* Top-Left Floating HUD + Legend (identical to ProjectFlowView) */}
      <div className="flow-top-left-panel">
        <div className="flow-levels-hud">
          <div className="hud-title-badge">
            <span className="hud-label">{hudLabel}</span>
            <span className="hud-target-name">{hudTitle}</span>
          </div>
          <div className="hud-actions">
            {activeFilePath && onOpenFile && (
              <button
                className="hud-action-btn"
                onClick={() => onOpenFile(activeFilePath)}
                title={`Open ${activeFilePath}`}
              >
                Open File
              </button>
            )}
            <button
              className="hud-action-btn"
              onClick={() => fitView({ padding: 0.25, duration: 250 })}
              title="Fit view"
            >
              Fit
            </button>
            {pinnedId && (
              <button
                className="hud-action-btn"
                onClick={() => setPinnedId(null)}
                title="Clear pinned focus"
              >
                Reset Focus
              </button>
            )}
            {hasCatalog && onOpenCatalog && (
              <button
                className="hud-action-btn"
                onClick={onOpenCatalog}
                title="Browse all items as overview grid"
              >
                All Overview
              </button>
            )}
            {onRefresh && (
              <button className="hud-action-btn" onClick={onRefresh} title="Refresh graph">
                Refresh
              </button>
            )}
            <button
              className="hud-action-btn"
              onClick={() => focusInspectorSidebar(false)}
              title="Open Contextual Inspector sidebar"
            >
              Inspector
            </button>
          </div>
        </div>

        <div className="flow-edge-legend">
          <div
            className="edge-legend-header"
            onClick={() => setIsLegendOpen((prev) => !prev)}
            title={isLegendOpen ? 'Collapse Legend' : 'Expand Legend'}
          >
            <span className="edge-legend-title">Connection Types</span>
            <span className="edge-legend-toggle">{isLegendOpen ? '▾' : '▸'}</span>
          </div>
          {isLegendOpen && (
            <div className="edge-legend-items">
              {edgeTypes.map((et) => {
                const visuals = getEdgeVisuals(et.id);
                const checked = visibleEdgeTypes[et.id] !== false;
                return (
                  <label
                    key={et.id}
                    className={`edge-legend-item ${!checked ? 'is-dimmed' : ''}`}
                    title={`Toggle ${et.label}`}
                  >
                    <input
                      type="checkbox"
                      className="edge-legend-checkbox"
                      checked={checked}
                      onChange={() =>
                        setVisibleEdgeTypes((prev) => ({ ...prev, [et.id]: !checked }))
                      }
                    />
                    <svg width="34" height="12" viewBox="0 0 34 12" style={{ flexShrink: 0 }}>
                      <line
                        x1="0"
                        y1="6"
                        x2="22"
                        y2="6"
                        stroke={visuals.stroke}
                        strokeWidth="1.2"
                        strokeDasharray={visuals.strokeDasharray}
                      />
                      <polygon points="21 2, 32 6, 21 10" fill={visuals.stroke} />
                    </svg>
                    <span className="edge-legend-label">{et.label}</span>
                  </label>
                );
              })}

              {allowTransitiveReduction && (
                <label
                  className={`edge-legend-item ${hideTransitive ? 'is-active' : 'is-dimmed'}`}
                  title="Hide redundant transitive shortcut edges"
                  style={{ marginTop: 4, paddingTop: 4, borderTop: '1px solid rgba(255,255,255,0.08)' }}
                >
                  <input
                    type="checkbox"
                    className="edge-legend-checkbox"
                    checked={hideTransitive}
                    onChange={(e) => setHideTransitive(e.target.checked)}
                  />
                  <span className="edge-legend-label">Hide transitive</span>
                </label>
              )}
            </div>
          )}
        </div>
      </div>

      <ReactFlow
        nodes={rfNodes}
        edges={rfEdges}
        onNodesChange={onNodesChange}
        onEdgesChange={onEdgesChange}
        nodeTypes={nodeTypes}
        nodesConnectable={false}
        autoPanOnConnect={false}
        connectOnClick={false}
        onPaneClick={() => {
          setPinnedId(null);
          onSelectNode?.(null);
        }}
        fitViewOptions={{ padding: 0.25 }}
        minZoom={0.2}
        maxZoom={2}
        proOptions={{ hideAttribution: true }}
      >
        <Background color="rgba(255,255,255,0.06)" gap={20} />
        <Controls />
        <MiniMap
          nodeColor={(n) => {
            const d = n.data as unknown as ProjectCardData | undefined;
            return d?.isCenter ? '#c084fc' : d?.customBadgeColor || '#38bdf8';
          }}
          maskColor="rgba(0, 0, 0, 0.6)"
          style={{ background: '#1e1e1e', border: '1px solid #333' }}
        />
      </ReactFlow>
    </div>
  );
};

export const FlowGraphView: React.FC<FlowGraphViewProps> = ({
  hudLabel,
  groupsLabel = 'Items',
  overviewIcon = 'branch',
  emptyTitle,
  emptyDescription,
  loading,
  error,
  nodes,
  edges,
  edgeTypes,
  groups,
  selectedGroupId,
  onSelectGroup,
  buildCardSpec,
  defaultExpanded = true,
  allowTransitiveReduction = true,
  defaultHideTransitive = true,
  onOpenFile,
  onSelectNode,
  onRefresh,
}) => {
  const [searchTerm, setSearchTerm] = useState('');
  const [catalogMode, setCatalogMode] = useState(false);

  const hasGroups = Boolean(groups && groups.length > 0);
  const activeGroup = useMemo(() => {
    if (!groups || groups.length === 0) return null;
    return groups.find((g) => g.id === selectedGroupId) || groups[0];
  }, [groups, selectedGroupId]);

  const filteredGroups = useMemo(() => {
    if (!groups) return [];
    const q = searchTerm.trim().toLowerCase();
    if (!q) return groups;
    return groups.filter(
      (g) =>
        g.label.toLowerCase().includes(q) ||
        (g.filePath && g.filePath.toLowerCase().includes(q)) ||
        (g.sublabel && g.sublabel.toLowerCase().includes(q))
    );
  }, [groups, searchTerm]);

  const scopedData = useMemo(() => {
    if (!activeGroup) return { nodes, edges };
    const scopedNodes = nodes.filter((n) => activeGroup.nodeIds.has(n.id));
    const scopedEdges = edges.filter(
      (e) => activeGroup.nodeIds.has(e.source) && activeGroup.nodeIds.has(e.target)
    );
    return { nodes: scopedNodes, edges: scopedEdges };
  }, [nodes, edges, activeGroup]);

  if (loading && nodes.length === 0) {
    return (
      <div className="flow-canvas-container">
        <div className="flow-empty-state">
          <div className="empty-state-title">Loading {hudLabel}...</div>
        </div>
      </div>
    );
  }

  if (error) {
    return (
      <div className="flow-canvas-container">
        <div className="flow-empty-state">
          <div className="empty-state-title" style={{ color: '#f87171' }}>
            Failed to load {hudLabel}
          </div>
          <p className="empty-state-desc">{error}</p>
        </div>
      </div>
    );
  }

  if (nodes.length === 0) {
    return (
      <div className="flow-canvas-container">
        <div className="flow-empty-state">
          <div className="empty-state-icon"><GitBranchIcon size={28} /></div>
          <h3 className="empty-state-title">{emptyTitle}</h3>
          <p className="empty-state-desc">{emptyDescription}</p>
        </div>
      </div>
    );
  }

  if (catalogMode && hasGroups && groups) {
    return (
      <div
        className="flow-canvas-container"
        style={{ display: 'flex', flexDirection: 'column', overflow: 'hidden' }}
      >
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            padding: '10px 16px',
            borderBottom: '1px solid var(--border-color)',
            background: 'var(--bg-secondary)',
            gap: 12,
          }}
        >
          <div className="hud-title-badge">
            <span className="hud-label">{hudLabel}</span>
            <span className="hud-target-name">All ({groups.length})</span>
          </div>
          <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
            <input
              type="text"
              value={searchTerm}
              onChange={(e) => setSearchTerm(e.target.value)}
              placeholder={`Filter ${groups.length} items...`}
              style={{
                padding: '4px 9px',
                borderRadius: 5,
                border: '1px solid var(--border-color)',
                background: 'var(--bg-primary)',
                color: 'var(--text-primary)',
                fontSize: 12,
                width: 220,
              }}
            />
            <button
              className="hud-action-btn"
              style={{
                padding: '4px 10px',
                borderRadius: 5,
                border: '1px solid var(--border-color)',
                background: 'var(--bg-primary)',
                color: 'var(--text-primary)',
                cursor: 'pointer',
                fontSize: 12,
              }}
              onClick={() => setCatalogMode(false)}
            >
              Back to Flow
            </button>
          </div>
        </div>
        <div
          style={{
            flex: 1,
            overflowY: 'auto',
            padding: 16,
            display: 'grid',
            gridTemplateColumns: 'repeat(auto-fill, minmax(270px, 1fr))',
            gap: 12,
            alignContent: 'start',
          }}
        >
          {filteredGroups.map((g) => (
            <div
              key={g.id}
              className="project-card"
              style={{ width: '100%', minWidth: 0, maxWidth: 'none', cursor: 'pointer' }}
              onClick={() => {
                onSelectGroup?.(g.id);
                setCatalogMode(false);
              }}
            >
              <div className="card-top-box">
                <div className="project-card-header">
                  <div className="project-card-badges">
                    {g.badge && (
                      <span
                        className="project-badge"
                        style={{
                          backgroundColor: '#38bdf818',
                          color: '#38bdf8',
                          borderColor: '#38bdf844',
                        }}
                      >
                        {g.badge}
                      </span>
                    )}
                  </div>
                </div>
                <div className="project-card-title clickable-title">{g.label}</div>
                {g.sublabel && (
                  <div style={{ fontSize: 11, color: '#94a3b8', marginTop: 2, fontFamily: 'monospace' }}>
                    {g.sublabel}
                  </div>
                )}
              </div>
              {g.previewTags && g.previewTags.length > 0 && (
                <div
                  className="card-bottom-extension"
                  style={{ padding: '8px 10px', display: 'flex', flexWrap: 'wrap', gap: 5 }}
                >
                  {g.previewTags.slice(0, 7).map((tag) => (
                    <span key={tag} className="comms-item-badge">
                      {tag}
                    </span>
                  ))}
                  {g.previewTags.length > 7 && (
                    <span style={{ fontSize: 10.5, color: '#64748b' }}>
                      +{g.previewTags.length - 7}
                    </span>
                  )}
                </div>
              )}
            </div>
          ))}
        </div>
      </div>
    );
  }

  return (
    <div style={{ display: 'flex', width: '100%', height: '100%', minHeight: 0 }}>
      {hasGroups && groups && groups.length > 1 && (
        <aside
          style={{
            width: 248,
            borderRight: '1px solid var(--border-color)',
            background: 'var(--bg-secondary)',
            display: 'flex',
            flexDirection: 'column',
            padding: 10,
            gap: 8,
            flexShrink: 0,
          }}
        >
          <input
            type="text"
            value={searchTerm}
            onChange={(e) => setSearchTerm(e.target.value)}
            placeholder={`Search (${groups.length})...`}
            style={{
              width: '100%',
              boxSizing: 'border-box',
              padding: '5px 8px',
              borderRadius: 5,
              border: '1px solid var(--border-color)',
              background: 'var(--bg-primary)',
              color: 'var(--text-primary)',
              fontSize: 12,
              outline: 'none',
            }}
          />
          <div style={{ flex: 1, overflowY: 'auto', display: 'flex', flexDirection: 'column', gap: 5 }}>
            {filteredGroups.map((g) => {
              const isSel = activeGroup?.id === g.id;
              return (
                <button
                  key={g.id}
                  onClick={() => onSelectGroup?.(g.id)}
                  style={{
                    textAlign: 'left',
                    padding: '7px 9px',
                    borderRadius: 6,
                    border: `1.5px solid ${isSel ? '#c084fc' : 'var(--border-color)'}`,
                    background: isSel ? 'rgba(192, 132, 252, 0.14)' : '#1c1c24',
                    color: 'var(--text-primary)',
                    cursor: 'pointer',
                  }}
                >
                  <div
                    style={{
                      fontSize: 12,
                      fontWeight: 600,
                      overflow: 'hidden',
                      textOverflow: 'ellipsis',
                      whiteSpace: 'nowrap',
                    }}
                  >
                    {g.label}
                  </div>
                  {g.sublabel && (
                    <div
                      style={{
                        fontSize: 10.5,
                        color: '#94a3b8',
                        marginTop: 2,
                        fontFamily: 'monospace',
                      }}
                    >
                      {g.sublabel}
                    </div>
                  )}
                </button>
              );
            })}
          </div>
        </aside>
      )}

      <div style={{ flex: 1, minWidth: 0, height: '100%' }}>
        <ReactFlowProvider>
          <FlowCanvasInner
            hudLabel={hudLabel}
            hudTitle={activeGroup ? activeGroup.label : hudLabel}
            groupsLabel={groupsLabel}
            overviewIcon={overviewIcon}
            activeFilePath={activeGroup?.filePath}
            nodes={scopedData.nodes}
            edges={scopedData.edges}
            edgeTypes={edgeTypes}
            groups={groups}
            selectedGroupId={activeGroup?.id}
            onSelectGroup={onSelectGroup}
            buildCardSpec={buildCardSpec}
            defaultExpanded={defaultExpanded}
            allowTransitiveReduction={allowTransitiveReduction}
            defaultHideTransitive={defaultHideTransitive}
            hasCatalog={Boolean(groups && groups.length > 1)}
            onOpenCatalog={() => setCatalogMode(true)}
            onOpenFile={onOpenFile}
            onSelectNode={onSelectNode}
            onRefresh={onRefresh}
            fitKey={activeGroup?.id || hudLabel}
          />
        </ReactFlowProvider>
      </div>
    </div>
  );
};
