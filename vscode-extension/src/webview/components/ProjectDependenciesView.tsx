import React, { useEffect, useMemo, useState, useCallback } from 'react';
import { GraphData } from '../../../../proto/types';
import { OrbitConfig } from '../layout/orbitConfig';
import { useServerTransport } from '../services/webviewTransport';
import {
  UniversalGraphMap,
  InspectorPresetDefinition,
  InspectorOverviewModel,
} from './UniversalGraphMap';
import {
  PROJECT_DEP_TIERS,
  PROJECT_CALLS_TIERS,
  ProjectDependenciesEdgeMode,
  buildProjectDependenciesDisplayGraph,
} from './projectDependenciesModel';
import {
  appendGraphLimitParams,
  extractAvailableScopesFromGraph,
  useGraphLimits,
} from '../utils/graphLimits';

export interface ProjectDependenciesViewProps {
  serverHttpUrl?: string;
  scope?: string;
  onScopeChange?: (projectName: string) => void;
  onOpenProjectMap?: (projectName: string) => void;
  onOpenFile: (filePath: string, lineStart?: number) => void;
  onOpenNodeGrid?: () => void;
}

const PROJECT_DEP_ORBIT_CONFIG: OrbitConfig = {
  version: 1,
  orbits: [[0], [1], [2], [3], [4], [5], [6], [7], [8], [9]],
  kindTiers: {},
};

const STORAGE_KEY_EDGE_MODE = 'ce_pdeps_v1_edge_mode';
const STORAGE_KEY_MIN_CALLS = 'ce_pdeps_v1_min_calls';

function readStoredString(key: string, fallback: string): string {
  try {
    return window.localStorage.getItem(key) ?? fallback;
  } catch {
    return fallback;
  }
}

function writeStoredString(key: string, value: string): void {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // Ignore storage quota / sandbox restrictions
  }
}

function resolveBaseUrl(serverHttpUrl?: string): string | undefined {
  if (serverHttpUrl) return serverHttpUrl;
  const wsUrl = typeof window !== 'undefined' ? (window as any).__CE_CONFIG__?.wsUrl : undefined;
  return wsUrl?.replace(/^ws:\/\//, 'http://').replace(/^wss:\/\//, 'https://').replace(/\/ws$/, '');
}

export const ProjectDependenciesView: React.FC<ProjectDependenciesViewProps> = ({
  serverHttpUrl,
  scope = '',
  onScopeChange,
  onOpenFile,
  onOpenNodeGrid,
}) => {
  const { httpUrl: transportHttpUrl, connectionState } = useServerTransport();
  const graphLimits = useGraphLimits();
  const [graph, setGraph] = useState<GraphData | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [reloadToken, setReloadToken] = useState(0);
  const [forceLoad, setForceLoad] = useState(false);
  const [serverTypeFilters, setServerTypeFilters] = useState<{ hiddenTypes: string[]; groupedTypes: string[] }>({
    hiddenTypes: [],
    groupedTypes: [],
  });

  useEffect(() => {
    setForceLoad(false);
  }, [scope, graphLimits.maxNodes, graphLimits.maxEdges]);

  // Edge mode & call tolerance
  const [edgeMode, setEdgeMode] = useState<ProjectDependenciesEdgeMode>(() =>
    readStoredString(STORAGE_KEY_EDGE_MODE, 'manifest') === 'calls' ? 'calls' : 'manifest'
  );
  const [minCalls, setMinCalls] = useState<number>(() => {
    const parsed = parseInt(readStoredString(STORAGE_KEY_MIN_CALLS, '1'), 10);
    return Number.isFinite(parsed) && parsed >= 1 ? parsed : 1;
  });
  const [includeTypeRefs, setIncludeTypeRefs] = useState(false);
  const [hideIsolated, setHideIsolated] = useState(true);
  const [hideWiringOnly, setHideWiringOnly] = useState(false);

  // Filters
  const [hideTests, setHideTests] = useState(false);
  const [includeExternalPackages, setIncludeExternalPackages] = useState(false);
  const [cyclesOnly, setCyclesOnly] = useState(false);

  const handleEdgeModeChange = useCallback((next: ProjectDependenciesEdgeMode) => {
    setEdgeMode(next);
    writeStoredString(STORAGE_KEY_EDGE_MODE, next);
  }, []);

  const handleMinCallsChange = useCallback((next: number) => {
    const clamped = Math.max(1, Math.min(9999, Math.floor(Number.isFinite(next) ? next : 1)));
    setMinCalls(clamped);
    writeStoredString(STORAGE_KEY_MIN_CALLS, String(clamped));
  }, []);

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
      const baseQuery = `${currentBase}/api/view?view=project-dependencies&scope=${encodeURIComponent(scope)}&includeLibraries=${includeExternalPackages}`;
      const url = appendGraphLimitParams(baseQuery, graphLimits, forceLoad, serverTypeFilters);
      fetch(url)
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
    scope,
    includeExternalPackages,
    reloadToken,
    graphLimits.maxNodes,
    graphLimits.maxEdges,
    forceLoad,
    serverTypeFilters,
  ]);

  const allProjectOptions = useMemo(() => {
    const fromMeta = extractAvailableScopesFromGraph(graph);
    if (fromMeta.length > 0) return fromMeta;
    if (!graph?.nodes) return [];
    return graph.nodes
      .filter((n) => n.properties?.entity_kind !== 'Package')
      .map((n) => ({ id: n.id, name: n.name || n.id, kind: n.kind }))
      .sort((a, b) => a.name.localeCompare(b.name));
  }, [graph]);

  const displayResult = useMemo(
    () =>
      buildProjectDependenciesDisplayGraph(graph, {
        edgeMode,
        minCalls,
        includeTypeRefs,
        hideIsolated,
        hideWiringOnly,
        hideTests,
        cyclesOnly,
      }),
    [graph, edgeMode, minCalls, includeTypeRefs, hideIsolated, hideWiringOnly, hideTests, cyclesOnly]
  );

  const filteredGraph = displayResult.graph;
  const cycleCount = displayResult.cycleCount;
  const cycleNodeIds = displayResult.cycleNodeIds;

  const headerControls = (
    <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexShrink: 0 }}>
      <select
        className="project-map-project-dropdown"
        style={{
          height: 26,
          boxSizing: 'border-box',
          fontSize: 11,
          maxWidth: 210,
          background: 'var(--vscode-dropdown-background, #1e293b)',
          color: 'var(--vscode-dropdown-foreground, #f8fafc)',
          border: '1px solid var(--vscode-dropdown-border, #334155)',
          borderRadius: 4,
          padding: '0 6px',
          textOverflow: 'ellipsis',
          overflow: 'hidden',
          flexShrink: 0,
        }}
        value={scope}
        onChange={(e) => onScopeChange?.(e.target.value)}
        title="Filter by project neighborhood (1-hop upstream & downstream)"
      >
        <option value="">All Projects ({allProjectOptions.length})</option>
        {allProjectOptions.map((p) => (
          <option key={p.id} value={p.name}>
            {p.name} ({p.kind})
          </option>
        ))}
      </select>

      <div
        role="group"
        aria-label="Dependency edge mode"
        style={{
          display: 'inline-flex',
          height: 26,
          boxSizing: 'border-box',
          borderRadius: 4,
          overflow: 'hidden',
          border: '1px solid var(--vscode-dropdown-border, #334155)',
          background: 'var(--vscode-dropdown-background, #0f172a)',
          flexShrink: 0,
        }}
      >
        <button
          type="button"
          onClick={() => handleEdgeModeChange('manifest')}
          title="Manifest declarations (Cargo.toml / .csproj / package.json DEPENDS_ON)"
          style={{
            border: 'none',
            padding: '0 8px',
            fontSize: 11,
            fontWeight: edgeMode === 'manifest' ? 600 : 400,
            cursor: 'pointer',
            background: edgeMode === 'manifest' ? 'rgba(52, 211, 153, 0.22)' : 'transparent',
            color: edgeMode === 'manifest' ? '#34d399' : '#94a3b8',
          }}
        >
          Manifest
        </button>
        <button
          type="button"
          onClick={() => handleEdgeModeChange('calls')}
          title="Actual production function calls between projects (excludes test suites)"
          style={{
            border: 'none',
            borderLeft: '1px solid var(--vscode-dropdown-border, #334155)',
            padding: '0 8px',
            fontSize: 11,
            fontWeight: edgeMode === 'calls' ? 600 : 400,
            cursor: 'pointer',
            background: edgeMode === 'calls' ? 'rgba(56, 189, 248, 0.22)' : 'transparent',
            color: edgeMode === 'calls' ? '#38bdf8' : '#94a3b8',
          }}
        >
          Calls
        </button>
      </div>

      {edgeMode === 'calls' && (
        <div
          title={`Hide project call edges with fewer than ${minCalls} production ${includeTypeRefs ? 'calls/type refs' : 'calls'}`}
          style={{
            display: 'inline-flex',
            alignItems: 'center',
            gap: 3,
            height: 26,
            boxSizing: 'border-box',
            padding: '0 5px',
            borderRadius: 4,
            border: '1px solid rgba(56, 189, 248, 0.4)',
            background: 'rgba(15, 23, 42, 0.78)',
            color: '#cbd5e1',
            fontSize: 11,
            flexShrink: 0,
          }}
        >
          <span style={{ color: '#94a3b8', whiteSpace: 'nowrap' }}>Min ≥</span>
          <button
            type="button"
            aria-label="Decrease minimum calls threshold"
            onClick={() => handleMinCallsChange(minCalls - 1)}
            disabled={minCalls <= 1}
            style={{
              width: 18,
              height: 18,
              padding: 0,
              border: 'none',
              borderRadius: 3,
              background: 'rgba(51, 65, 85, 0.7)',
              color: minCalls <= 1 ? '#475569' : '#f8fafc',
              cursor: minCalls <= 1 ? 'default' : 'pointer',
              fontSize: 12,
              lineHeight: '18px',
            }}
          >
            −
          </button>
          <input
            type="number"
            min={1}
            max={9999}
            value={minCalls}
            onChange={(e) => handleMinCallsChange(parseInt(e.target.value, 10))}
            aria-label="Minimum calls threshold"
            style={{
              width: 38,
              height: 18,
              padding: '0 2px',
              textAlign: 'center',
              fontSize: 11,
              fontWeight: 600,
              color: '#38bdf8',
              background: 'transparent',
              border: 'none',
              outline: 'none',
            }}
          />
          <button
            type="button"
            aria-label="Increase minimum calls threshold"
            onClick={() => handleMinCallsChange(minCalls + 1)}
            style={{
              width: 18,
              height: 18,
              padding: 0,
              border: 'none',
              borderRadius: 3,
              background: 'rgba(51, 65, 85, 0.7)',
              color: '#f8fafc',
              cursor: 'pointer',
              fontSize: 12,
              lineHeight: '18px',
            }}
          >
            +
          </button>
        </div>
      )}
    </div>
  );

  const inspectorOverviewSlot = useMemo<InspectorOverviewModel>(() => {
    const nodes = filteredGraph?.nodes ?? [];
    const edges = filteredGraph?.edges ?? [];
    const workloads = nodes.filter(
      (n) => n.kind === 'Service' || n.kind === 'App' || n.kind === 'Worker' || n.kind === 'CliTool'
    ).length;
    const libraries = nodes.filter(
      (n) => n.kind === 'Library' && n.properties?.entity_kind !== 'Package'
    ).length;
    const tests = nodes.filter(
      (n) => n.kind === 'TestSuite' || n.properties?.is_test === 'true'
    ).length;

    const subtitle =
      edgeMode === 'calls'
        ? `${nodes.length} projects · ${edges.length} CALLS edges (min ≥ ${minCalls})`
        : `${nodes.length} projects · ${edges.length} DEPENDS_ON edges${
            displayResult.wiringOnlyCount > 0 ? ` · ${displayResult.wiringOnlyCount} wiring/0-call` : ''
          }`;

    return {
      title: scope ? `Scope: ${scope}` : edgeMode === 'calls' ? 'Project Calls' : 'Project Dependencies',
      subtitle,
      metrics:
        edgeMode === 'calls'
          ? [
              { label: 'Workloads', value: workloads, color: '#fbbf24' },
              { label: 'Libraries', value: libraries, color: '#38bdf8' },
              { label: includeTypeRefs ? 'Calls + Types' : 'Calls', value: displayResult.totalCallsSum, color: '#34d399' },
              { label: 'Cycles', value: cycleCount, color: cycleCount > 0 ? '#fb7185' : '#94a3b8', highlight: cycleCount > 0 },
            ]
          : [
              { label: 'Workloads', value: workloads, color: '#fbbf24' },
              { label: 'Libraries', value: libraries, color: '#38bdf8' },
              { label: 'Tests', value: tests, color: '#34d399' },
              { label: 'Cycles', value: cycleCount, color: cycleCount > 0 ? '#fb7185' : '#94a3b8', highlight: cycleCount > 0 },
            ],
      actionBanner: cycleCount > 0 ? {
        text: `${cycleCount} project ${edgeMode === 'calls' ? 'call' : 'dependency'} cycle${cycleCount === 1 ? '' : 's'} (${cycleNodeIds.size} projects)`,
        actionLabel: cyclesOnly ? 'ISOLATING' : 'ISOLATE',
        isActive: cyclesOnly,
        presetId: 'cyclesOnly',
        onAction: () => setCyclesOnly((v) => !v),
      } : undefined,
    };
  }, [
    filteredGraph,
    scope,
    edgeMode,
    minCalls,
    includeTypeRefs,
    displayResult.totalCallsSum,
    displayResult.wiringOnlyCount,
    cycleCount,
    cycleNodeIds.size,
    cyclesOnly,
  ]);

  const visibilityPresetsSlot = useMemo<InspectorPresetDefinition[]>(() => [
    ...(cycleCount > 0 ? [{
      id: 'cyclesOnly',
      label: 'Cycles Only',
      description: `Isolate ${cycleCount} circular project ${edgeMode === 'calls' ? 'call' : 'dependency'} component${cycleCount === 1 ? '' : 's'}`,
      icon: 'warning',
      isActive: cyclesOnly,
      onToggle: () => setCyclesOnly((v) => !v),
      badge: cycleCount,
    }] : []),
    ...(edgeMode === 'calls' ? [
      {
        id: 'includeTypeRefs',
        label: '+ Type References',
        description: 'Count USES_TYPE / IMPLEMENTS / INHERITS edges alongside CALLS (for model/contract libraries)',
        icon: 'code',
        isActive: includeTypeRefs,
        onToggle: () => setIncludeTypeRefs((v) => !v),
      },
      {
        id: 'hideIsolated',
        label: 'Hide Isolated Projects',
        description: `Hide projects with no call edges at threshold ≥ ${minCalls}`,
        icon: 'target',
        isActive: hideIsolated,
        onToggle: () => setHideIsolated((v) => !v),
      },
    ] : [
      ...(displayResult.wiringOnlyCount > 0 ? [{
        id: 'hideWiringOnly',
        label: 'Hide 0-Call Wiring',
        description: 'Hide manifest dependencies with 0 production calls/type refs (DI wiring or unused deps)',
        icon: 'plug',
        isActive: hideWiringOnly,
        onToggle: () => setHideWiringOnly((v) => !v),
        badge: displayResult.wiringOnlyCount,
      }] : []),
      {
        id: 'includeExternalPackages',
        label: 'External Packages',
        description: 'Include third-party NuGet / npm / PyPI / Cargo packages (Orbit 5)',
        icon: 'package',
        isActive: includeExternalPackages,
        onToggle: () => setIncludeExternalPackages((v) => !v),
      },
    ]),
    {
      id: 'hideTests',
      label: 'Hide Test Projects',
      description: 'Hide unit, integration & benchmark test suites (Orbit 4)',
      icon: 'flask',
      isActive: hideTests,
      onToggle: () => setHideTests((v) => !v),
    },
  ], [
    cycleCount,
    cyclesOnly,
    edgeMode,
    includeTypeRefs,
    hideIsolated,
    minCalls,
    hideWiringOnly,
    displayResult.wiringOnlyCount,
    hideTests,
    includeExternalPackages,
  ]);

  const handleRefresh = useCallback(() => {
    setReloadToken((t) => t + 1);
  }, []);

  return (
    <UniversalGraphMap
      graph={filteredGraph}
      serverHttpUrl={serverHttpUrl}
      loading={loading}
      error={error}
      hudLabel={edgeMode === 'calls' ? 'C2 Project Call Topology' : 'C2 Project Dependency Topology'}
      hudTitle={`${edgeMode === 'calls' ? 'Project Calls' : 'Project Dependencies'}${scope ? `: ${scope}` : ''}`}
      headerControlsSlot={headerControls}
      tierDefinitions={edgeMode === 'calls' ? PROJECT_CALLS_TIERS : PROJECT_DEP_TIERS}
      defaultOrbitConfig={PROJECT_DEP_ORBIT_CONFIG}
      defaultLayoutName="concentric-barycentric"
      storagePrefix="ce_pdeps_v1_"
      inspectorOverviewSlot={inspectorOverviewSlot}
      visibilityPresetsSlot={visibilityPresetsSlot}
      onOpenFile={onOpenFile}
      onRefresh={handleRefresh}
      scopeOptions={allProjectOptions}
      scopeLabel="project"
      onSelectScope={onScopeChange}
      onOpenNodeGrid={onOpenNodeGrid}
      onForceLoad={() => setForceLoad(true)}
      onTypeFiltersChange={setServerTypeFilters}
    />
  );
};
