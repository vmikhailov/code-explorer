import React, { useEffect, useMemo, useState, useCallback } from 'react';
import { GraphData, GraphNode } from '../../../../proto/types';
import { useServerTransport } from '../services/webviewTransport';
import {
  FlowGraphView,
  FlowEdgeTypeDef,
  FlowGraphEdgeInput,
  FlowScopeGroup,
  FlowCardSpec,
} from './FlowGraphView';
import { ProjectCardProtocolRow } from './ProjectCardNode';
import { EdgeCategory } from './flowEdgeRenderer';
import { ZapIcon, PackageIcon } from './Icons';
import {
  appendGraphLimitParams,
  evaluateGraphSizeGuard,
  useGraphLimits,
} from '../utils/graphLimits';
import { GraphTooLargeGuard } from './GraphTooLargeGuard';

export interface CicdPipelineViewProps {
  serverHttpUrl?: string;
  onOpenFile: (filePath: string, lineStart?: number) => void;
  onSelectNode?: (node: GraphNode | null) => void;
  onOpenNodeGrid?: () => void;
}

const CICD_EDGE_TYPES: FlowEdgeTypeDef[] = [
  { id: 'service_call', label: 'Needs / Triggers' },
  { id: 'library', label: 'Deploys / Targets' },
];

const STAGE_COLORS = ['#c084fc', '#38bdf8', '#60a5fa', '#818cf8', '#a78bfa', '#fbbf24', '#34d399'];

function resolveBaseUrl(serverHttpUrl?: string): string | undefined {
  if (serverHttpUrl) return serverHttpUrl;
  const wsUrl = typeof window !== 'undefined' ? (window as any).__CE_CONFIG__?.wsUrl : undefined;
  return wsUrl?.replace(/^ws:\/\//, 'http://').replace(/^wss:\/\//, 'https://').replace(/\/ws$/, '');
}

export const CicdPipelineView: React.FC<CicdPipelineViewProps> = ({
  serverHttpUrl,
  onOpenFile,
  onSelectNode,
  onOpenNodeGrid,
}) => {
  const { httpUrl: transportHttpUrl, connectionState } = useServerTransport();
  const graphLimits = useGraphLimits();
  const [graph, setGraph] = useState<GraphData | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [selectedWorkflow, setSelectedWorkflow] = useState<string>('');
  const [reloadToken, setReloadToken] = useState(0);
  const [forceLoad, setForceLoad] = useState(false);

  useEffect(() => {
    setForceLoad(false);
  }, [graphLimits.maxNodes, graphLimits.maxEdges]);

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
      fetch(appendGraphLimitParams(`${currentBase}/api/view?view=cicd`, graphLimits, forceLoad))
        .then(async (res) => {
          if (!res.ok) throw new Error(`HTTP ${res.status}: ${await res.text()}`);
          return (await res.json()) as GraphData;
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

  const { groups, edges } = useMemo(() => {
    const nodes = graph?.nodes || [];
    const rawEdges = graph?.edges || [];

    const mappedEdges: FlowGraphEdgeInput[] = rawEdges.map((e, idx) => {
      const isFlow = e.kind === 'TRIGGERS' || e.kind === 'DEPENDS_ON';
      return {
        id: e.id || `cicd-e-${idx}`,
        source: e.source,
        target: e.target,
        category: isFlow ? 'service_call' : 'library',
        label: (e as any).label || e.kind,
      };
    });

    const byWf = new Map<
      string,
      {
        id: string;
        filePath: string;
        jobNames: string[];
        maxStage: number;
        nodeIds: Set<string>;
      }
    >();

    for (const n of nodes) {
      const wfName =
        (n as any).domain ||
        (n.properties?.workflow as string) ||
        (n.kind === 'Ingress' ? n.name : '');
      if (!wfName) continue;
      let g = byWf.get(wfName);
      if (!g) {
        g = { id: wfName, filePath: n.filePath || '', jobNames: [], maxStage: 0, nodeIds: new Set() };
        byWf.set(wfName, g);
      }
      g.nodeIds.add(n.id);
      if (n.kind === 'Ingress') {
        if (n.filePath) g.filePath = n.filePath;
      } else {
        g.jobNames.push(n.name);
        const st = Number((n as any).tier ?? n.properties?.stage ?? 1);
        if (st > g.maxStage) g.maxStage = st;
      }
    }

    // Attach downstream target nodes connected to a workflow's jobs
    for (const g of byWf.values()) {
      for (const e of mappedEdges) {
        if (g.nodeIds.has(e.source) && !g.nodeIds.has(e.target)) {
          g.nodeIds.add(e.target);
        }
      }
    }

    const sortedGroups: FlowScopeGroup[] = Array.from(byWf.values())
      .sort((a, b) => b.maxStage - a.maxStage || b.jobNames.length - a.jobNames.length || a.id.localeCompare(b.id))
      .map((g) => ({
        id: g.id,
        label: g.id,
        sublabel: `${g.jobNames.length} jobs · ${g.maxStage} stages`,
        badge: `${g.jobNames.length} jobs`,
        filePath: g.filePath,
        previewTags: g.jobNames,
        nodeIds: g.nodeIds,
      }));

    return { groups: sortedGroups, edges: mappedEdges };
  }, [graph]);

  useEffect(() => {
    if (groups.length > 0 && (!selectedWorkflow || !groups.some((g) => g.id === selectedWorkflow))) {
      setSelectedWorkflow(groups[0].id);
    }
  }, [groups, selectedWorkflow]);

  const buildCardSpec = useCallback(
    (
      node: GraphNode,
      counts: { inByCat: Record<EdgeCategory, number>; outByCat: Record<EdgeCategory, number> }
    ): FlowCardSpec => {
      const stage = Number((node as any).tier ?? node.properties?.stage ?? 1);
      const isWorkflow = node.kind === 'Ingress' || stage === 0;
      const isTarget =
        node.kind === 'Container' ||
        node.kind === 'CloudResource' ||
        node.kind === 'CloudService' ||
        node.kind === 'Project' ||
        node.kind === 'Service';

      const inFlow = counts.inByCat.service_call || 0;
      const outFlow = counts.outByCat.service_call || 0;
      const inTarget = counts.inByCat.library || 0;
      const outTarget = counts.outByCat.library || 0;

      const rows: ProjectCardProtocolRow[] = [];
      if (isTarget) {
        rows.push({
          id: 'row-targets',
          categoryType: 'library',
          protocol: 'Target',
          icon: <PackageIcon size={11} />,
          left: {
            hasHandle: true,
            handleId: 'target-libs',
            category: 'libsIn',
            verb: 'by',
            count: inTarget,
            color: '#34d399',
            active: inTarget > 0,
          },
          right: {
            hasHandle: false,
            handleId: 'source-none',
            category: 'none',
            verb: '',
            count: 0,
            color: '#64748b',
            active: false,
          },
        });
      } else {
        rows.push({
          id: 'row-stage',
          categoryType: 'service_call',
          protocol: 'Flow',
          icon: <ZapIcon size={11} />,
          left: {
            hasHandle: !isWorkflow,
            handleId: 'target-calls',
            category: 'acceptsIn',
            verb: 'needs',
            count: inFlow,
            color: '#38bdf8',
            active: inFlow > 0,
          },
          right: {
            hasHandle: true,
            handleId: 'source-calls',
            category: 'callsOut',
            verb: 'triggers',
            count: outFlow,
            color: '#38bdf8',
            active: outFlow > 0,
          },
        });
        if (outTarget > 0) {
          rows.push({
            id: 'row-targets',
            categoryType: 'library',
            protocol: 'Targets',
            icon: <PackageIcon size={11} />,
            left: {
              hasHandle: false,
              handleId: 'target-none',
              category: 'none',
              verb: '',
              count: 0,
              color: '#64748b',
              active: false,
            },
            right: {
              hasHandle: true,
              handleId: 'source-libs',
              category: 'libsOut',
              verb: 'deploys',
              count: outTarget,
              color: '#34d399',
              active: outTarget > 0,
            },
          });
        }
      }

      const provider = (node.properties?.provider as string) || undefined;
      const runner = (node.properties?.runs_on as string) || (node.properties?.runner as string) || undefined;

      return {
        badgeLabel: isWorkflow ? 'Workflow' : isTarget ? node.kind : `Stage ${stage}`,
        badgeColor: isTarget
          ? '#34d399'
          : STAGE_COLORS[Math.min(stage, STAGE_COLORS.length - 1)] || '#38bdf8',
        secondaryBadge: runner || provider,
        isCenter: isWorkflow,
        rows,
      };
    },
    []
  );

  const sizeGuard = useMemo(
    () =>
      evaluateGraphSizeGuard({
        graph,
        nodeCount: groups.length > 0 ? (groups.find((g) => g.id === selectedWorkflow)?.nodeIds.size ?? 0) : (graph?.nodes?.length ?? 0),
        edgeCount: edges.length,
        limits: graphLimits,
        profile: 'canvas',
        forceBypass: forceLoad,
      }),
    [graph, groups, selectedWorkflow, edges.length, graphLimits, forceLoad]
  );

  if (sizeGuard.isGuarded) {
    return (
      <div className="flow-canvas-container" style={{ display: 'flex', flexDirection: 'column', overflow: 'hidden' }}>
        <GraphTooLargeGuard
          guard={sizeGuard}
          viewTitle="CI/CD Pipelines"
          onOpenNodeGrid={onOpenNodeGrid}
          onLoadAnyway={() => setForceLoad(true)}
        />
      </div>
    );
  }

  return (
    <FlowGraphView
      hudLabel="CI/CD Pipeline"
      groupsLabel="Workflows"
      overviewIcon="rocket"
      emptyTitle="No CI/CD Workflows Found"
      emptyDescription="Supports GitHub Actions (.github/workflows/*.yml), GitLab CI, Azure Pipelines, and CircleCI."
      loading={loading}
      error={error}
      nodes={graph?.nodes || []}
      edges={edges}
      edgeTypes={CICD_EDGE_TYPES}
      groups={groups}
      selectedGroupId={selectedWorkflow}
      onSelectGroup={setSelectedWorkflow}
      buildCardSpec={buildCardSpec}
      defaultExpanded
      allowTransitiveReduction
      defaultHideTransitive
      onOpenFile={onOpenFile}
      onSelectNode={onSelectNode}
      onRefresh={() => setReloadToken((t) => t + 1)}
    />
  );
};
