import React, { useEffect, useMemo, useState, useCallback, useRef } from 'react';
import { DeploymentGraphData, DeploymentZoneMetaDto, GraphData, GraphNode } from '../../../../proto/types';
import { useServerTransport } from '../services/webviewTransport';
import { CloudServiceIcon } from './CloudIcons';
import { EdgeCategory } from './flowEdgeRenderer';
import {
  FlowInspectorSyncedState,
  FlowInspectorAction,
  FlowInspectorConnectionRef,
} from './inspector/inspectorContext';
import { useInspectorSync, focusInspectorSidebar } from './inspector/useInspectorSync';
import {
  appendGraphLimitParams,
  evaluateGraphSizeGuard,
  useGraphLimits,
} from '../utils/graphLimits';
import { GraphTooLargeGuard } from './GraphTooLargeGuard';

export interface DeploymentMapViewProps {
  serverHttpUrl?: string;
  onOpenFile: (filePath: string, lineStart?: number) => void;
  onOpenNodeGrid?: () => void;
}

interface ZoneMetaDto {
  id: string;
  title: string;
  subtitle: string;
  provider: string;
  icon: string;
  count: number;
}

interface DeploymentEdge {
  id: string;
  source: string;
  target: string;
  kind: string;
  label: string;
  edgeLayer: 'traffic' | 'data' | 'config';
}

interface RenderedSvgEdge {
  id: string;
  d: string;
  color: string;
  layer: 'traffic' | 'data' | 'config';
  dashed: boolean;
  active: boolean;
  highlighted: boolean;
}

const LAYER_META: Array<{ id: number; label: string; color: string }> = [
  { id: 0, label: 'Edge & Ingress', color: '#38bdf8' },
  { id: 1, label: 'Workloads & Compute', color: '#60a5fa' },
  { id: 2, label: 'Data & Messaging', color: '#c084fc' },
  { id: 3, label: 'Storage & Secrets', color: '#fbbf24' },
];

const EDGE_LAYER_SPECS: Array<{
  id: 'traffic' | 'data' | 'config';
  category: EdgeCategory;
  label: string;
  color: string;
  dashed: boolean;
}> = [
  { id: 'traffic', category: 'service_call', label: 'Traffic / Routing', color: '#38bdf8', dashed: false },
  { id: 'data', category: 'database', label: 'Data / Cache / Queue', color: '#c084fc', dashed: false },
  { id: 'config', category: 'messaging', label: 'Secrets & Volumes', color: '#fbbf24', dashed: true },
];

const ZONE_ACCENT: Record<string, string> = {
  cloudflare: '#f97316',
  aws: '#f59e0b',
  gcp: '#38bdf8',
  azure: '#60a5fa',
  kubernetes: '#38bdf8',
  helm: '#818cf8',
  docker: '#38bdf8',
  cloud: '#a78bfa',
  runtime: '#34d399',
};

function colorForIconKind(iconKind: string): string {
  switch (iconKind) {
    case 'cloudflare':
    case 'kv':
    case 'queue':
      return '#f97316';
    case 'ingress':
    case 'k8s':
    case 'docker':
    case 'pod':
      return '#38bdf8';
    case 'postgres':
    case 'storage':
    case 's3':
      return '#c084fc';
    case 'redis':
    case 'secret':
      return '#fbbf24';
    default:
      return '#34d399';
  }
}

function resolveBaseUrl(serverHttpUrl?: string): string | undefined {
  if (serverHttpUrl) return serverHttpUrl;
  const wsUrl = typeof window !== 'undefined' ? window.__CE_CONFIG__?.wsUrl : undefined;
  return wsUrl?.replace(/^ws:\/\//, 'http://').replace(/^wss:\/\//, 'https://').replace(/\/ws$/, '');
}

function computeChainHighlight(
  edges: DeploymentEdge[],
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
 * Cloud Deployment & Infrastructure Map:
 * Nested provider/cluster/namespace zones + provider-specific outline SVG icons +
 * click-to-trace Bezier traffic/data/config edges + shared Contextual Inspector sync.
 */
export const DeploymentMapView: React.FC<DeploymentMapViewProps> = ({
  serverHttpUrl,
  onOpenFile,
  onOpenNodeGrid,
}) => {
  const { httpUrl: transportHttpUrl, connectionState } = useServerTransport();
  const graphLimits = useGraphLimits();
  const [graph, setGraph] = useState<DeploymentGraphData | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [selectedZoneId, setSelectedZoneId] = useState<string>('all');
  const [selectedNodeId, setSelectedNodeId] = useState<string | null>(null);
  const [forceLoad, setForceLoad] = useState(false);

  useEffect(() => {
    setForceLoad(false);
  }, [graphLimits.maxNodes, graphLimits.maxEdges]);
  const [activeEdgeLayers, setActiveEdgeLayers] = useState<Record<'traffic' | 'data' | 'config', boolean>>({
    traffic: true,
    data: true,
    config: true,
  });
  const [reloadToken, setReloadToken] = useState(0);
  const [svgEdges, setSvgEdges] = useState<RenderedSvgEdge[]>([]);
  const [svgBounds, setSvgBounds] = useState<{ w: number; h: number }>({ w: 1000, h: 600 });
  const [zoom, setZoom] = useState<number>(1);

  const viewportRef = useRef<HTMLDivElement | null>(null);
  const stageRef = useRef<HTMLDivElement | null>(null);
  const cardRefs = useRef<Map<string, HTMLDivElement>>(new Map());
  const zoomRef = useRef(zoom);
  zoomRef.current = zoom;

  useEffect(() => {
    const baseUrl = serverHttpUrl || transportHttpUrl || resolveBaseUrl(serverHttpUrl);
    if (!baseUrl) {
      setLoading(true);
      setError(null);
      return;
    }
    let cancelled = false;
    let retryTimer: ReturnType<typeof setTimeout> | null = null;
    setLoading(true);
    setError(null);

    const loadWithRetry = (attempt: number) => {
      const currentBase = serverHttpUrl || transportHttpUrl || resolveBaseUrl(serverHttpUrl) || baseUrl;
      fetch(appendGraphLimitParams(`${currentBase}/api/view?view=infrastructure`, graphLimits, forceLoad))
        .then(async (res) => {
          if (!res.ok) throw new Error(`HTTP ${res.status}: ${await res.text()}`);
          return (await res.json()) as DeploymentGraphData;
        })
        .then((data) => {
          if (cancelled) return;
          setGraph(data);
          setError(null);
          setLoading(false);
        })
        .catch((err: unknown) => {
          if (cancelled) return;
          if (attempt < 5) {
            retryTimer = setTimeout(() => loadWithRetry(attempt + 1), 500);
            return;
          }
          setError(err instanceof Error ? err.message : String(err));
          setLoading(false);
        });
    };

    loadWithRetry(0);
    return () => {
      cancelled = true;
      if (retryTimer) clearTimeout(retryTimer);
    };
  }, [
    serverHttpUrl,
    transportHttpUrl,
    connectionState === 'connected',
    reloadToken,
    graphLimits.maxNodes,
    graphLimits.maxEdges,
    forceLoad,
  ]);

  const allZones = useMemo<DeploymentZoneMetaDto[]>(() => {
    const meta = graph?.metadata;
    return Array.isArray(meta?.zones) ? meta.zones : [];
  }, [graph]);

  const allNodes = useMemo<GraphNode[]>(() => graph?.nodes || [], [graph]);

  const allEdges = useMemo<DeploymentEdge[]>(() => {
    return (graph?.edges || []).map((e, idx) => {
      const rawLayer = (e.properties?.edgeLayer as string) || 'traffic';
      const edgeLayer =
        rawLayer === 'data' || rawLayer === 'config' ? rawLayer : 'traffic';
      return {
        id: e.id || `dep-e-${idx}`,
        source: e.source,
        target: e.target,
        kind: e.kind || 'DEPENDS_ON',
        label: e.label || (e.kind || 'depends on').toLowerCase(),
        edgeLayer,
      };
    });
  }, [graph]);

  const { visibleZones, visibleNodes, visibleEdges } = useMemo(() => {
    const scopedNodes =
      selectedZoneId === 'all'
        ? allNodes
        : allNodes.filter((n) => (n.domain || n.properties?.zoneId) === selectedZoneId);
    const idSet = new Set(scopedNodes.map((n) => n.id));
    const scopedEdges = allEdges.filter(
      (e) => activeEdgeLayers[e.edgeLayer] && idSet.has(e.source) && idSet.has(e.target)
    );
    const activeZoneSet = new Set(
      scopedNodes.map((n) => n.domain || n.properties?.zoneId).filter((z): z is string => Boolean(z))
    );
    const zones = allZones.filter((z) => activeZoneSet.has(z.id));
    return { visibleZones: zones, visibleNodes: scopedNodes, visibleEdges: scopedEdges };
  }, [allNodes, allEdges, allZones, selectedZoneId, activeEdgeLayers]);

  const highlightSet = useMemo(
    () => computeChainHighlight(visibleEdges, selectedNodeId),
    [visibleEdges, selectedNodeId]
  );

  // Recompute SVG Bezier curves between real rendered node boxes (normalized by current zoom)
  const recomputeEdges = useCallback(() => {
    const stage = stageRef.current;
    if (!stage) return;
    const z = zoomRef.current || 1;
    const sRect = stage.getBoundingClientRect();
    setSvgBounds({ w: stage.offsetWidth, h: stage.offsetHeight });

    const layerColor = new Map(EDGE_LAYER_SPECS.map((s) => [s.id, s]));
    const zoneByNode = new Map(
      visibleNodes.map((n) => [n.id, n.domain || n.properties?.zoneId || ''])
    );
    const next: RenderedSvgEdge[] = [];

    for (const e of visibleEdges) {
      const isCrossZone = zoneByNode.get(e.source) !== zoneByNode.get(e.target);
      // Avoid long stray vertical lines shooting across unrelated zones when nothing is selected
      if (isCrossZone && !selectedNodeId && visibleZones.length > 2) {
        continue;
      }
      const elA = cardRefs.current.get(e.source);
      const elB = cardRefs.current.get(e.target);
      if (!elA || !elB) continue;
      const ra = elA.getBoundingClientRect();
      const rb = elB.getBoundingClientRect();
      const a = {
        left: (ra.left - sRect.left) / z,
        right: (ra.right - sRect.left) / z,
        top: (ra.top - sRect.top) / z,
        bottom: (ra.bottom - sRect.top) / z,
        cx: (ra.left - sRect.left + ra.width / 2) / z,
        cy: (ra.top - sRect.top + ra.height / 2) / z,
      };
      const b = {
        left: (rb.left - sRect.left) / z,
        right: (rb.right - sRect.left) / z,
        top: (rb.top - sRect.top) / z,
        bottom: (rb.bottom - sRect.top) / z,
        cx: (rb.left - sRect.left + rb.width / 2) / z,
        cy: (rb.top - sRect.top + rb.height / 2) / z,
      };

      let d: string;
      if (Math.abs(a.cx - b.cx) < 110) {
        // Same-column connection: arc cleanly outside the right gutter so edges NEVER pass through intermediate cards
        const dy = Math.abs(b.cy - a.cy);
        const arcOut = Math.min(84, Math.max(26, dy * 0.28));
        const x1 = a.right;
        const y1 = a.cy;
        const x2 = b.right;
        const y2 = b.cy;
        d = `M ${x1} ${y1} C ${x1 + arcOut} ${y1}, ${x2 + arcOut} ${y2}, ${x2} ${y2}`;
      } else {
        const ltr = b.left >= a.right - 20;
        const x1 = ltr ? a.right : a.left;
        const y1 = a.cy;
        const x2 = ltr ? b.left : b.right;
        const y2 = b.cy;
        const dx = Math.max(36, Math.abs(x2 - x1) * 0.45);
        d = `M ${x1} ${y1} C ${x1 + (ltr ? dx : -dx)} ${y1}, ${x2 + (ltr ? -dx : dx)} ${y2}, ${x2} ${y2}`;
      }

      const spec = layerColor.get(e.edgeLayer) || EDGE_LAYER_SPECS[0];
      const active = !highlightSet || (highlightSet.has(e.source) && highlightSet.has(e.target));
      next.push({
        id: e.id,
        d,
        color: spec.color,
        layer: e.edgeLayer,
        dashed: spec.dashed,
        active,
        highlighted: Boolean(highlightSet && active),
      });
    }
    setSvgEdges(next);
  }, [visibleEdges, visibleNodes, visibleZones.length, selectedNodeId, highlightSet]);

  useEffect(() => {
    const raf = requestAnimationFrame(recomputeEdges);
    const stage = stageRef.current;
    const ro = stage ? new ResizeObserver(() => recomputeEdges()) : null;
    if (stage && ro) ro.observe(stage);
    window.addEventListener('resize', recomputeEdges);
    return () => {
      cancelAnimationFrame(raf);
      ro?.disconnect();
      window.removeEventListener('resize', recomputeEdges);
    };
  }, [recomputeEdges, visibleNodes, visibleZones]);

  const handleFitView = useCallback(() => {
    const vp = viewportRef.current;
    const st = stageRef.current;
    if (!vp || !st) {
      setZoom(1);
      return;
    }
    const pad = 36;
    const availW = Math.max(240, vp.clientWidth - pad);
    const sw = Math.max(1, st.offsetWidth);
    const nextZoom = Math.max(0.25, Math.min(1, +(availW / sw).toFixed(3)));
    setZoom(nextZoom);
    vp.scrollTo({ top: 0, left: 0 });
  }, []);

  const handleStepZoom = useCallback((factor: number) => {
    setZoom((prevZ) => Math.max(0.25, Math.min(2, +(prevZ * factor).toFixed(3))));
  }, []);

  // Ctrl/Cmd + Wheel zooms; plain wheel scrolls vertically naturally
  useEffect(() => {
    const vp = viewportRef.current;
    if (!vp) return;
    const onWheel = (ev: WheelEvent) => {
      if (!ev.ctrlKey && !ev.metaKey) return;
      ev.preventDefault();
      const factor = ev.deltaY < 0 ? 1.1 : 1 / 1.1;
      setZoom((prevZ) => Math.max(0.25, Math.min(2, +(prevZ * factor).toFixed(3))));
    };
    vp.addEventListener('wheel', onWheel, { passive: false });
    return () => vp.removeEventListener('wheel', onWheel);
  }, [allNodes.length]);

  useEffect(() => {
    const t = setTimeout(() => handleFitView(), 50);
    return () => clearTimeout(t);
  }, [selectedZoneId, allNodes.length, handleFitView]);

  // Sync with shared Contextual VS Code Inspector (`FlowInspectorContext`)
  const inspectorState = useMemo<FlowInspectorSyncedState>(() => {
    const byId = new Map(visibleNodes.map((n) => [n.id, n]));
    const sel = selectedNodeId ? byId.get(selectedNodeId) || null : null;

    const toRef = (nodeId: string, relationLabel: string): FlowInspectorConnectionRef | null => {
      const n = byId.get(nodeId);
      if (!n) return null;
      const iconKind = (n.properties?.iconKind as string) || 'server';
      return {
        id: n.id,
        name: n.displayName || n.name || n.id,
        badgeLabel: (n.properties?.resource_type as string) || n.kind || 'Resource',
        badgeColor: colorForIconKind(iconKind),
        relationLabel,
      };
    };

    const upstream: FlowInspectorConnectionRef[] = [];
    const downstream: FlowInspectorConnectionRef[] = [];
    if (sel) {
      for (const e of visibleEdges) {
        if (e.target === sel.id) {
          const r = toRef(e.source, e.label);
          if (r) upstream.push(r);
        } else if (e.source === sel.id) {
          const r = toRef(e.target, e.label);
          if (r) downstream.push(r);
        }
      }
    }

    const selProps: Array<{ key: string; value: string }> = [];
    if (sel?.properties) {
      for (const [k, v] of Object.entries(sel.properties)) {
        if (v === undefined || v === null || v === '') continue;
        if (k === 'file_path' || k === 'path' || k === 'name' || k === 'iconKind' || k === 'zoneId') continue;
        const str = typeof v === 'string' ? v : JSON.stringify(v);
        if (str.length <= 160) selProps.push({ key: k, value: str });
      }
    }

    const activeZoneMeta = allZones.find((z) => z.id === selectedZoneId);
    const stats = graph?.metadata?.stats || {};

    return {
      contextKind: 'flow',
      hudLabel: 'Deployment Map',
      hudTitle: activeZoneMeta ? activeZoneMeta.title : 'All Cloud Zones',
      groupsLabel: 'Zones',
      overview: {
        title: activeZoneMeta ? activeZoneMeta.title : 'Deployment & Infrastructure',
        subtitle: activeZoneMeta ? activeZoneMeta.subtitle : 'Cloud Providers, Clusters & Containers',
        icon: 'cloud',
        metrics: [
          { label: 'Zones', value: visibleZones.length, color: '#38bdf8' },
          { label: 'Resources', value: visibleNodes.length, color: '#60a5fa' },
          { label: 'Containers', value: stats.containers ?? 0, color: '#34d399' },
          { label: 'Links', value: visibleEdges.length, color: '#c084fc' },
        ],
      },
      selectedNode: sel
        ? {
            id: sel.id,
            name: sel.displayName || sel.name || sel.id,
            kind: sel.kind || 'CloudResource',
            badgeLabel: (sel.properties?.resource_type as string) || sel.kind || 'Resource',
            badgeColor: colorForIconKind((sel.properties?.iconKind as string) || 'server'),
            secondaryBadge: (sel.properties?.provider as string) || (sel.properties?.layerLabel as string),
            filePath: sel.filePath,
            lineStart: sel.lineStart,
            properties: selProps,
          }
        : null,
      upstream,
      downstream,
      groups: [
        {
          id: 'all',
          label: 'All Cloud Zones',
          sublabel: `${allNodes.length} resources · ${allZones.length} zones`,
          active: selectedZoneId === 'all',
        },
        ...allZones.map((z) => ({
          id: z.id,
          label: z.title,
          sublabel: `${z.count} resources · ${z.subtitle}`,
          active: selectedZoneId === z.id,
        })),
      ],
      filters: EDGE_LAYER_SPECS.map((s) => ({
        id: s.category,
        label: s.label,
        color: s.color,
        active: activeEdgeLayers[s.id],
      })),
      allowTransitiveReduction: false,
      hideTransitive: false,
      allCardsExpanded: true,
    };
  }, [
    visibleNodes,
    visibleEdges,
    visibleZones,
    selectedNodeId,
    selectedZoneId,
    allZones,
    allNodes.length,
    graph,
    activeEdgeLayers,
  ]);

  const handleInspectorAction = useCallback(
    (action: FlowInspectorAction) => {
      switch (action.type) {
        case 'FLOW_SELECT_NODE':
          setSelectedNodeId(action.nodeId);
          break;
        case 'FLOW_SELECT_GROUP':
          setSelectedZoneId(action.groupId);
          setSelectedNodeId(null);
          break;
        case 'FLOW_TOGGLE_EDGE_TYPE': {
          const match = EDGE_LAYER_SPECS.find((s) => s.category === action.category);
          if (match) {
            setActiveEdgeLayers((prev) => ({ ...prev, [match.id]: !prev[match.id] }));
          }
          break;
        }
        case 'FLOW_OPEN_FILE':
          onOpenFile(action.filePath, action.lineStart);
          break;
        case 'FLOW_FIT_VIEW':
          handleFitView();
          break;
        case 'FLOW_REFRESH':
          setReloadToken((t) => t + 1);
          break;
      }
    },
    [onOpenFile, handleFitView]
  );

  useInspectorSync(inspectorState, handleInspectorAction);

  const sizeGuard = useMemo(
    () =>
      evaluateGraphSizeGuard({
        graph: graph as unknown as GraphData | null,
        nodeCount: visibleNodes.length,
        edgeCount: visibleEdges.length,
        limits: graphLimits,
        profile: 'canvas',
        forceBypass: forceLoad,
      }),
    [graph, visibleNodes.length, visibleEdges.length, graphLimits, forceLoad]
  );

  if (loading && !graph) {
    return (
      <div className="flow-canvas-container">
        <div className="flow-empty-state">
          <div className="empty-state-title">Loading Deployment &amp; Infrastructure Map...</div>
        </div>
      </div>
    );
  }

  if (error) {
    return (
      <div className="flow-canvas-container">
        <div className="flow-empty-state">
          <div className="empty-state-title" style={{ color: '#f87171' }}>
            Failed to load Deployment Map
          </div>
          <p className="empty-state-desc">{error}</p>
        </div>
      </div>
    );
  }

  if (sizeGuard.isGuarded) {
    return (
      <div className="flow-canvas-container" style={{ display: 'flex', flexDirection: 'column', overflow: 'hidden' }}>
        <GraphTooLargeGuard
          guard={sizeGuard}
          viewTitle="Deployment Map"
          scopeOptions={allZones.map((z) => ({ id: z.id, name: z.title, kind: z.provider }))}
          scopeLabel="zone"
          onSelectScope={
            allZones.length > 0 && !sizeGuard.isServerGuarded
              ? (zoneTitle) => {
                  const found = allZones.find((z) => z.title === zoneTitle || z.id === zoneTitle);
                  if (found) setSelectedZoneId(found.id);
                }
              : undefined
          }
          onOpenNodeGrid={onOpenNodeGrid}
          onLoadAnyway={() => setForceLoad(true)}
        />
      </div>
    );
  }

  if (allNodes.length === 0) {
    return (
      <div className="flow-canvas-container">
        <div className="flow-empty-state">
          <div style={{ color: '#38bdf8', marginBottom: 8 }}>
            <CloudServiceIcon kind="cloud" size={32} />
          </div>
          <h3 className="empty-state-title">No Infrastructure Resources Found</h3>
          <p className="empty-state-desc">
            Supports Dockerfile, docker-compose, Kubernetes manifests, Helm charts, Terraform (.tf), CloudFormation, Bicep, and Cloudflare Wrangler.
          </p>
        </div>
      </div>
    );
  }

  return (
    <div
      className="flow-canvas-container"
      style={{ display: 'flex', flexDirection: 'column', overflow: 'hidden' }}
    >
      {/* Top Bar: Zone Switcher + Edge Layer Filters + Actions */}
      <div
        style={{
          display: 'flex',
          flexWrap: 'wrap',
          alignItems: 'center',
          justifyContent: 'space-between',
          gap: 10,
          padding: '8px 14px',
          borderBottom: '1px solid var(--border-color)',
          background: 'var(--bg-secondary)',
          flexShrink: 0,
        }}
      >
        <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
          <span
            style={{
              fontSize: 10.5,
              fontWeight: 700,
              textTransform: 'uppercase',
              letterSpacing: '0.6px',
              color: '#38bdf8',
              marginRight: 4,
            }}
          >
            Deployment Map
          </span>
          <button
            type="button"
            onClick={() => {
              setSelectedZoneId('all');
              setSelectedNodeId(null);
            }}
            style={{
              padding: '4px 10px',
              borderRadius: 6,
              border: `1px solid ${selectedZoneId === 'all' ? '#38bdf8' : 'var(--border-color)'}`,
              background: selectedZoneId === 'all' ? 'rgba(56, 189, 248, 0.16)' : 'var(--bg-primary)',
              color: 'var(--text-primary)',
              fontSize: 11.5,
              fontWeight: 600,
              cursor: 'pointer',
            }}
          >
            All Zones ({allZones.length})
          </button>
          {allZones.map((z) => {
            const act = selectedZoneId === z.id;
            const accent = ZONE_ACCENT[z.provider] || '#38bdf8';
            return (
              <button
                key={z.id}
                type="button"
                onClick={() => {
                  setSelectedZoneId(z.id);
                  setSelectedNodeId(null);
                }}
                style={{
                  display: 'inline-flex',
                  alignItems: 'center',
                  gap: 6,
                  padding: '4px 10px',
                  borderRadius: 6,
                  border: `1px solid ${act ? accent : 'var(--border-color)'}`,
                  background: act ? `${accent}22` : 'var(--bg-primary)',
                  color: 'var(--text-primary)',
                  fontSize: 11.5,
                  fontWeight: 500,
                  cursor: 'pointer',
                }}
              >
                <span style={{ color: accent }}>
                  <CloudServiceIcon kind={z.icon} size={13} />
                </span>
                <span>{z.title}</span>
                <span style={{ fontSize: 10.5, fontFamily: 'monospace', color: '#94a3b8' }}>
                  {z.count}
                </span>
              </button>
            );
          })}
        </div>

        <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
          {EDGE_LAYER_SPECS.map((s) => (
            <label
              key={s.id}
              style={{
                display: 'inline-flex',
                alignItems: 'center',
                gap: 5,
                fontSize: 11,
                cursor: 'pointer',
                opacity: activeEdgeLayers[s.id] ? 1 : 0.45,
              }}
            >
              <input
                type="checkbox"
                checked={activeEdgeLayers[s.id]}
                onChange={() =>
                  setActiveEdgeLayers((prev) => ({ ...prev, [s.id]: !prev[s.id] }))
                }
              />
              <svg width="20" height="10" viewBox="0 0 20 10">
                <line
                  x1="0"
                  y1="5"
                  x2="14"
                  y2="5"
                  stroke={s.color}
                  strokeWidth="1.5"
                  strokeDasharray={s.dashed ? '3 2' : undefined}
                />
                <polygon points="13 2, 19 5, 13 8" fill={s.color} />
              </svg>
              <span>{s.label}</span>
            </label>
          ))}

          {/* Toolbar Zoom Controls matching Architecture Map / Mermaid */}
          <div
            style={{
              display: 'inline-flex',
              alignItems: 'center',
              border: '1px solid var(--border-color)',
              borderRadius: 6,
              overflow: 'hidden',
              background: 'var(--bg-primary)',
            }}
          >
            <button
              type="button"
              onClick={() => handleStepZoom(1 / 1.15)}
              title="Zoom Out"
              style={{ padding: '3px 8px', border: 'none', background: 'transparent', color: 'var(--text-primary)', cursor: 'pointer', fontSize: 13 }}
            >
              −
            </button>
            <button
              type="button"
              onClick={() => setZoom(1)}
              title="Reset zoom to 100%"
              style={{
                padding: '3px 7px',
                border: 'none',
                borderLeft: '1px solid var(--border-color)',
                borderRight: '1px solid var(--border-color)',
                background: 'transparent',
                color: '#cbd5e1',
                cursor: 'pointer',
                fontSize: 11,
                fontFamily: 'monospace',
                minWidth: 44,
              }}
            >
              {Math.round(zoom * 100)}%
            </button>
            <button
              type="button"
              onClick={() => handleStepZoom(1.15)}
              title="Zoom In"
              style={{ padding: '3px 8px', border: 'none', background: 'transparent', color: 'var(--text-primary)', cursor: 'pointer', fontSize: 13 }}
            >
              +
            </button>
            <button
              type="button"
              onClick={handleFitView}
              title="Fit width to viewport"
              style={{
                padding: '3px 8px',
                border: 'none',
                borderLeft: '1px solid var(--border-color)',
                background: 'rgba(56, 189, 248, 0.12)',
                color: '#38bdf8',
                cursor: 'pointer',
                fontSize: 11,
                fontWeight: 600,
              }}
            >
              Fit
            </button>
          </div>

          {selectedNodeId && (
            <button
              type="button"
              className="hud-action-btn"
              style={{ padding: '4px 9px', borderRadius: 5, border: '1px solid var(--border-color)', background: 'var(--bg-primary)', color: 'var(--text-primary)', cursor: 'pointer', fontSize: 11 }}
              onClick={() => setSelectedNodeId(null)}
            >
              Reset Focus
            </button>
          )}
          <button
            type="button"
            className="hud-action-btn"
            style={{ padding: '4px 9px', borderRadius: 5, border: '1px solid var(--border-color)', background: 'var(--bg-primary)', color: 'var(--text-primary)', cursor: 'pointer', fontSize: 11 }}
            onClick={() => setReloadToken((t) => t + 1)}
          >
            Refresh
          </button>
          <button
            type="button"
            className="hud-action-btn"
            style={{ padding: '4px 9px', borderRadius: 5, border: '1px solid rgba(56,189,248,0.4)', background: 'rgba(56,189,248,0.12)', color: '#38bdf8', cursor: 'pointer', fontSize: 11, fontWeight: 600 }}
            onClick={() => focusInspectorSidebar(false)}
          >
            Inspector
          </button>
        </div>
      </div>

      {/* Scrollable Cloud Deployment Canvas (native vertical + horizontal scrollbars, Fit-to-Width zoom) */}
      <div
        ref={viewportRef}
        style={{
          flex: 1,
          position: 'relative',
          overflow: 'auto',
          padding: 18,
        }}
        onClick={() => {
          if (selectedNodeId) setSelectedNodeId(null);
        }}
      >
        <div
          style={{
            width: Math.ceil(svgBounds.w * zoom),
            height: Math.ceil(svgBounds.h * zoom),
            position: 'relative',
          }}
        >
          <div
            ref={stageRef}
            style={{
              position: 'absolute',
              top: 0,
              left: 0,
              transformOrigin: '0 0',
              transform: `scale(${zoom})`,
              width: 'max-content',
              display: 'grid',
              gridTemplateColumns: 'repeat(2, max-content)',
              gap: 18,
              alignItems: 'start',
            }}
          >
          {/* SVG Bezier Edge Overlay */}
          <svg
            width={svgBounds.w}
            height={svgBounds.h}
            style={{ position: 'absolute', inset: 0, pointerEvents: 'none', overflow: 'visible', zIndex: 2 }}
          >
            <defs>
              {EDGE_LAYER_SPECS.map((s) => (
                <marker
                  key={s.id}
                  id={`dep-arrow-${s.id}`}
                  viewBox="0 0 10 10"
                  refX="8"
                  refY="5"
                  markerWidth="6"
                  markerHeight="6"
                  orient="auto-start-reverse"
                >
                  <path d="M 0 1.5 L 8.5 5 L 0 8.5 z" fill={s.color} />
                </marker>
              ))}
            </defs>
            {svgEdges.map((edge) => (
              <path
                key={edge.id}
                d={edge.d}
                fill="none"
                stroke={edge.color}
                strokeWidth={edge.highlighted ? 2.1 : 1.35}
                strokeOpacity={edge.active ? (edge.highlighted ? 0.96 : 0.65) : 0.1}
                strokeDasharray={edge.highlighted ? '6 4' : edge.dashed ? '5 4' : undefined}
                markerEnd={`url(#dep-arrow-${edge.layer})`}
              />
            ))}
          </svg>

          {/* Nested Cloud / Cluster / Namespace Zones */}
          {visibleZones.map((zone) => {
            const zoneNodes = visibleNodes.filter(
              (n) => (n.domain || n.properties?.zoneId) === zone.id
            );
            const accent = ZONE_ACCENT[zone.provider] || '#38bdf8';
            const activeLayersInZone = LAYER_META.filter((lm) =>
              zoneNodes.some((n) => Number(n.tier ?? 1) === lm.id)
            );
            const totalSubCols = activeLayersInZone.reduce((acc, lm) => {
              const cnt = zoneNodes.filter((n) => Number(n.tier ?? 1) === lm.id).length;
              return acc + (cnt >= 10 ? 3 : cnt >= 5 ? 2 : 1);
            }, 0);
            const isWideZone = visibleZones.length === 1 || totalSubCols >= 4;

            return (
              <section
                key={zone.id}
                style={{
                  position: 'relative',
                  zIndex: 1,
                  gridColumn: isWideZone ? '1 / -1' : undefined,
                  justifySelf: 'start',
                  width: 'fit-content',
                  borderRadius: 12,
                  border: `1.5px dashed ${accent}66`,
                  background: 'rgba(28, 28, 36, 0.55)',
                  padding: 14,
                  display: 'flex',
                  flexDirection: 'column',
                  gap: 12,
                }}
              >
                <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 18 }}>
                  <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                    <span style={{ color: accent }}>
                      <CloudServiceIcon kind={zone.icon} size={18} />
                    </span>
                    <span style={{ fontSize: 13, fontWeight: 700, color: 'var(--text-primary)' }}>
                      {zone.title}
                    </span>
                    <span
                      style={{
                        fontSize: 10.5,
                        fontFamily: 'monospace',
                        padding: '1px 6px',
                        borderRadius: 4,
                        background: `${accent}1a`,
                        color: accent,
                      }}
                    >
                      {zoneNodes.length}
                    </span>
                  </div>
                  {zone.subtitle && (
                    <span
                      style={{
                        display: 'inline-flex',
                        alignItems: 'center',
                        gap: 5,
                        fontSize: 11,
                        fontFamily: 'monospace',
                        color: '#94a3b8',
                      }}
                    >
                      <CloudServiceIcon kind="terraform" size={13} />
                      <span>{zone.subtitle}</span>
                    </span>
                  )}
                </div>

                {/* Deployment Layer Columns inside the Zone (no horizontal scrollbar) */}
                <div style={{ display: 'flex', alignItems: 'stretch', gap: 24, paddingBottom: 2 }}>
                  {activeLayersInZone.map((lm) => {
                    const colNodes = zoneNodes.filter((n) => Number(n.tier ?? 1) === lm.id);
                    const subCols = colNodes.length > 10 ? 3 : colNodes.length > 4 ? 2 : 1;
                    return (
                      <div
                        key={lm.id}
                        style={{
                          borderRadius: 9,
                          border: '1px solid rgba(255,255,255,0.08)',
                          background: 'rgba(15, 23, 42, 0.45)',
                          padding: 10,
                          display: 'flex',
                          flexDirection: 'column',
                          gap: 10,
                          minWidth: subCols > 1 ? subCols * 206 : 210,
                          flexShrink: 0,
                        }}
                      >
                        <div
                          style={{
                            fontSize: 10,
                            fontWeight: 700,
                            textTransform: 'uppercase',
                            letterSpacing: '0.5px',
                            color: '#94a3b8',
                            display: 'flex',
                            justifyContent: 'space-between',
                          }}
                        >
                          <span>{lm.label}</span>
                          <span style={{ fontFamily: 'monospace' }}>{colNodes.length}</span>
                        </div>

                        <div
                          style={{
                            display: 'grid',
                            gridTemplateColumns: `repeat(${subCols}, minmax(194px, 224px))`,
                            gap: 10,
                          }}
                        >
                          {colNodes.map((n) => {
                            const iconKind = (n.properties?.iconKind as string) || 'server';
                            const color = colorForIconKind(iconKind);
                            const sub =
                              (n.properties?.resource_type as string) ||
                              (n.properties?.base_image as string) ||
                              (n.properties?.image as string) ||
                              n.kind;
                            const isSel = selectedNodeId === n.id;
                            const dimmed = Boolean(highlightSet && !highlightSet.has(n.id));
                            return (
                              <div
                                key={n.id}
                                ref={(el) => {
                                  if (el) cardRefs.current.set(n.id, el);
                                  else cardRefs.current.delete(n.id);
                                }}
                                onMouseDown={(ev) => ev.stopPropagation()}
                                onClick={(ev) => {
                                  ev.stopPropagation();
                                  setSelectedNodeId((prev) => (prev === n.id ? null : n.id));
                                }}
                                onDoubleClick={(ev) => {
                                  ev.stopPropagation();
                                  if (n.filePath) onOpenFile(n.filePath, n.lineStart);
                                }}
                                title={n.filePath ? `${n.name}\n${n.filePath} (double-click to open)` : n.name}
                                style={{
                                  cursor: 'pointer',
                                  borderRadius: 9,
                                  border: `1.5px solid ${isSel ? '#38bdf8' : 'rgba(148, 163, 184, 0.22)'}`,
                                  background: '#1c1c24',
                                  padding: '8px 10px',
                                  display: 'flex',
                                  alignItems: 'center',
                                  gap: 10,
                                  minWidth: 196,
                                  maxWidth: 236,
                                  opacity: dimmed ? 0.22 : 1,
                                  boxShadow: isSel
                                    ? '0 0 0 1.5px rgba(56, 189, 248, 0.45), 0 6px 16px rgba(0,0,0,0.4)'
                                    : '0 2px 8px rgba(0,0,0,0.28)',
                                  transition: 'opacity 0.14s ease, border-color 0.14s ease, box-shadow 0.14s ease',
                                  userSelect: 'none',
                                }}
                              >
                                <div
                                  style={{
                                    width: 34,
                                    height: 34,
                                    borderRadius: 8,
                                    display: 'flex',
                                    alignItems: 'center',
                                    justifyContent: 'center',
                                    flexShrink: 0,
                                    color,
                                    border: `1px solid ${color}44`,
                                    background: `${color}16`,
                                  }}
                                >
                                  <CloudServiceIcon kind={iconKind} size={18} />
                                </div>
                                <div style={{ minWidth: 0, flex: 1 }}>
                                  <div
                                    style={{
                                      fontSize: 12,
                                      fontWeight: 600,
                                      color: '#f1f5f9',
                                      overflow: 'hidden',
                                      textOverflow: 'ellipsis',
                                      whiteSpace: 'nowrap',
                                    }}
                                  >
                                    {n.displayName || n.name}
                                  </div>
                                  <div
                                    style={{
                                      fontSize: 10.5,
                                      color: '#94a3b8',
                                      fontFamily: 'monospace',
                                      overflow: 'hidden',
                                      textOverflow: 'ellipsis',
                                      whiteSpace: 'nowrap',
                                    }}
                                  >
                                    {sub}
                                  </div>
                                </div>
                              </div>
                            );
                          })}
                        </div>
                      </div>
                    );
                  })}
                </div>
              </section>
            );
          })}
          </div>
        </div>
      </div>
    </div>
  );
};
