import React, { useState, useEffect, useRef, useCallback, useMemo, useSyncExternalStore } from 'react';
import {
  WebSocketMessage,
  HandshakeRequest,
  HandshakeResponse,
  GetArchitectureRequest,
  GetDependenciesRequest,
  ExecuteCypherRequest,
  TriggerScanRequest,
  ScanProgressEvent,
  QueryResponse,
  ErrorResponse,
  GraphData,
  GraphNode,
  isProjectKind,
} from '../../../proto/types';
import { Toolbar } from './components/Toolbar';
import { ProjectFlowView, EdgeCategory } from './components/ProjectFlowView';
import { CytoscapeView } from './components/CytoscapeView';
import { LayeredArchitectureView } from './components/LayeredArchitectureView';
import { DomainArchitectureView } from './components/DomainArchitectureView';
import { BoundedContextMapView } from './components/BoundedContextMapView';
import { C1SystemContextView } from './components/C1SystemContextView';
import { NodeGridView, NodeCategorySelection } from './components/NodeGridView';
import { MermaidDiagramView } from './components/MermaidDiagramView';
import {
  SettingsView,
  AiSettings,
  ExtensionGeneralSettings,
  ModelDescriptor,
  ProviderBackendStatus,
} from './components/SettingsView';
import { GateEditorView } from './components/GateEditorView';
import { ProjectMapView } from './components/ProjectMapView';
import { ProjectDependenciesView } from './components/ProjectDependenciesView';
import { CicdPipelineView } from './components/CicdPipelineView';
import { DeploymentMapView } from './components/DeploymentMapView';
import { OntologyExplorerView } from './components/OntologyExplorerView';
import { IconLegendView } from './components/IconLegendView';
import { DomainIdentifierView } from './components/DomainIdentifierView';
import {
  AlertTriangleIcon,
  CheckCircleIcon,
  InfoIcon,
  XCircleIcon,
  RefreshCwIcon,
  GitBranchIcon,
  FileTextIcon,
  LandmarkIcon,
} from './components/Icons';
import {
  CommandManager,
  CommandProvider,
  ViewMode,
  SELF_LOADING_VIEW_MODES,
  computeNeedsInitialGraph,
  ChangeViewModeCommand,
  SelectProjectCommand,
  ToggleShowTestsCommand,
  ToggleGroupLayersCommand,
  ToggleFlowEdgeTypeCommand,
  ToggleFlowCategoryCommand,
  ToggleFlowCardExpandCommand,
  ResetFlowLevelsCommand,
  ToggleLayerCollapseCommand,
  SelectDrawerNodeCommand,
} from './commands';

import { getVsCodeApi } from './vscodeApi';
import { useServerTransport, webviewTransport } from './services/webviewTransport';
import { GraphRenderLimits, isServerGraphTooLarge, useGraphLimits } from './utils/graphLimits';

declare global {
  interface Window {
    __CE_CONFIG__?: {
      viewMode?: ViewMode;
      wsUrl?: string;
      workspaceRoot?: string;
      project?: string;
      initialGridCategory?: NodeCategorySelection;
      graphLimits?: Partial<GraphRenderLimits>;
    };
  }
}

const vscodeApi = getVsCodeApi();

const logToExtension = (level: 'INFO' | 'WARN' | 'ERROR', message: string) => {
  if (level === 'ERROR') {
    console.error(`[CodeExplorer Webview] ${message}`);
  } else if (level === 'WARN') {
    console.warn(`[CodeExplorer Webview] ${message}`);
  } else {
    console.log(`[CodeExplorer Webview] ${message}`);
  }
  if (vscodeApi) {
    try {
      vscodeApi.postMessage({
        type: 'LOG',
        level,
        message,
      });
    } catch {}
  }
};

export interface HistoryItem {
  viewMode: ViewMode;
  selectedProject: string;
}

export interface ErrorInfo {
  code?: string;
  message: string;
  details?: string;
  timestamp: number;
}

interface ErrorBoundaryProps {
  children: React.ReactNode;
  onLogError?: (error: Error, info: React.ErrorInfo) => void;
}

interface ErrorBoundaryState {
  hasError: boolean;
  error: Error | null;
}

class ErrorBoundary extends React.Component<ErrorBoundaryProps, ErrorBoundaryState> {
  constructor(props: ErrorBoundaryProps) {
    super(props);
    this.state = { hasError: false, error: null };
  }

  static getDerivedStateFromError(error: Error): Partial<ErrorBoundaryState> {
    return { hasError: true, error };
  }

  componentDidCatch(error: Error, errorInfo: React.ErrorInfo) {
    this.props.onLogError?.(error, errorInfo);
  }

  render() {
    if (this.state.hasError) {
      return (
        <div className="view-error-fallback">
          <div className="error-fallback-card">
            <div className="error-fallback-icon"><AlertTriangleIcon size={24} /></div>
            <h2>View Render Error</h2>
            <p className="error-fallback-msg">
              {this.state.error?.message || 'An unexpected error occurred while rendering this view.'}
            </p>
            {this.state.error?.stack && (
              <pre className="error-fallback-stack">{this.state.error.stack}</pre>
            )}
            <button
              className="error-action-btn primary"
              onClick={() => this.setState({ hasError: false, error: null })}
            >
              Retry View
            </button>
          </div>
        </div>
      );
    }
    return this.props.children;
  }
}

const VIEW_MODE_GRID: ViewMode = 'grid';

export const App: React.FC = () => {
  const initialConfig = typeof window !== 'undefined' ? window.__CE_CONFIG__ : undefined;
  const savedState = vscodeApi?.getState();

  const [viewMode, setViewMode] = useState<ViewMode>(() => {
    return (initialConfig?.viewMode || savedState?.viewMode || 'semantic') as ViewMode;
  });
  const [connectionStatus, setConnectionStatus] = useState<
    'connecting' | 'connected' | 'reconnecting' | 'disconnected' | 'error'
  >('connecting');
  const [allProjects, setAllProjects] = useState<string[]>([]);
  const [projectPaths, setProjectPaths] = useState<Record<string, string>>({});
  const [selectedProject, setSelectedProject] = useState<string>(() => {
    return initialConfig?.project || savedState?.selectedProject || '';
  });
  const [projectMapProject, setProjectMapProject] = useState<string>(() => {
    if (initialConfig?.viewMode === 'project' && initialConfig.project) return initialConfig.project;
    return savedState?.projectMapProject || '';
  });
  const handleProjectMapProjectChange = useCallback((projectName: string) => {
    setProjectMapProject(projectName);
    if (vscodeApi) {
      try {
        const current = vscodeApi.getState() || {};
        vscodeApi.setState({ ...current, projectMapProject: projectName });
      } catch {}
    }
  }, []);
  const [flowGraph, setFlowGraph] = useState<GraphData | null>(null);
  const [fullGraph, setFullGraph] = useState<GraphData | null>(null);
  const [c1Graph, setC1Graph] = useState<GraphData | null>(null);
  const [layersGraph, setLayersGraph] = useState<GraphData | null>(null);
  const [domainGraph, setDomainGraph] = useState<GraphData | null>(null);
  const [clusterModeOverride, setClusterModeOverride] = useState<'off' | 'role' | 'domain' | null>(null);
  const [expandedClusters, setExpandedClusters] = useState<string[]>([]);
  const clusterModeOverrideRef = useRef<'off' | 'role' | 'domain' | null>(null);
  clusterModeOverrideRef.current = clusterModeOverride;
  const expandedClustersRef = useRef<string[]>([]);
  expandedClustersRef.current = expandedClusters;
  const [contextsGraph, setContextsGraph] = useState<GraphData | null>(null);
  const [focusTargetContext, setFocusTargetContext] = useState<{ contextName?: string; contextId?: string; domainId?: string } | null>(null);
  const [gateEditorRequest, setGateEditorRequest] = useState<{ gateId?: string; timestamp: number } | null>(null);
  const [cypherQuery, setCypherQuery] = useState<string>('');
  const [selectedDrawerNode, setSelectedDrawerNode] = useState<GraphNode | null>(null);
  const [drawerUsages, setDrawerUsages] = useState<Array<{
    sourceId: string;
    sourceName: string;
    sourceKind: string;
    relationship: string;
    filePath?: string;
    lineStart?: number;
    serviceName?: string;
  }> | null>(null);
  const [drawerUsagesLoading, setDrawerUsagesLoading] = useState<boolean>(false);
  const [drawerUsagesFilter, setDrawerUsagesFilter] = useState<string>('');
  const [showTests, setShowTests] = useState<boolean>(true);
  const [groupLayers, setGroupLayers] = useState<boolean>(true);

  // Graph Management & Scan State
  const [isScanning, setIsScanning] = useState<boolean>(false);
  const [scanProgress, setScanProgress] = useState<ScanProgressEvent | null>(null);
  const [scanNotification, setScanNotification] = useState<{ type: 'success' | 'error' | 'info'; text: string } | null>(null);
  const [graphStats, setGraphStats] = useState<{ totalNodes: number; totalEdges: number; serverVersion?: string } | null>(null);
  const [gridCategory, setGridCategory] = useState<NodeCategorySelection | null>(() => {
    return (initialConfig?.initialGridCategory as NodeCategorySelection) || null;
  });
  const { httpUrl: serverHttpUrl } = useServerTransport();
  const graphLimits = useGraphLimits();
  const graphLimitsRef = useRef<GraphRenderLimits>(graphLimits);
  graphLimitsRef.current = graphLimits;
  const serverHttpUrlRef = useRef<string | undefined>(serverHttpUrl);
  serverHttpUrlRef.current = serverHttpUrl;

  // AI & Extension Settings State
  const [aiSettings, setAiSettings] = useState<AiSettings | null>(null);
  const [extensionSettings, setExtensionSettings] = useState<ExtensionGeneralSettings | null>(null);
  const [builtinModels, setBuiltinModels] = useState<ModelDescriptor[]>([]);
  const [externalModels, setExternalModels] = useState<ModelDescriptor[]>([]);
  const [aiBackends, setAiBackends] = useState<ProviderBackendStatus[]>([]);
  const [isTestingAi, setIsTestingAi] = useState<boolean>(false);
  const [testAiResult, setTestAiResult] = useState<{ success: boolean; message: string } | null>(null);
  const [isFetchingModels, setIsFetchingModels] = useState<boolean>(false);
  const [fetchModelsError, setFetchModelsError] = useState<string | null>(null);

  // Active error and diagnostics state
  const [activeError, setActiveError] = useState<ErrorInfo | null>(null);
  const [showErrorDetails, setShowErrorDetails] = useState<boolean>(false);
  const [copiedError, setCopiedError] = useState<boolean>(false);
  const flowFitViewRef = useRef<(() => void) | null>(null);

  // Global dependency counts derived from full architecture graph
  const { projectInCounts, projectOutCounts } = useMemo(() => {
    const inMap: Record<string, number> = {};
    const outMap: Record<string, number> = {};

    const idToName: Record<string, string> = {};
    for (const n of fullGraph?.nodes || []) {
      idToName[n.id] = n.name;
    }

    for (const edge of fullGraph?.edges || []) {
      const srcName = idToName[edge.source] || edge.source;
      const tgtName = idToName[edge.target] || edge.target;

      outMap[edge.source] = (outMap[edge.source] || 0) + 1;
      outMap[srcName] = (outMap[srcName] || 0) + 1;

      inMap[edge.target] = (inMap[edge.target] || 0) + 1;
      inMap[tgtName] = (inMap[tgtName] || 0) + 1;
    }

    return { projectInCounts: inMap, projectOutCounts: outMap };
  }, [fullGraph]);

  // Aggregate business domains discovered from graph for quick domain override picker
  const availableDomains = useMemo(() => {
    const domains = new Set<string>();
    for (const node of fullGraph?.nodes || []) {
      if (node.properties?.domain) domains.add(node.properties.domain);
      if (node.properties?.intent_domain) domains.add(node.properties.intent_domain);
    }
    for (const node of contextsGraph?.nodes || []) {
      if (node.kind === 'Domain' && node.name) domains.add(node.name);
    }
    if (domains.size === 0) {
      return ['OrderManagement', 'BillingAndPayments', 'CoreDomain', 'UserInterface', 'SharedKernel'];
    }
    return Array.from(domains).sort();
  }, [fullGraph, contextsGraph]);

  // Command Manager for Universal Undo / Redo
  const commandManager = useMemo(() => new CommandManager(100), []);
  const commandSnapshot = useSyncExternalStore(
    (onStoreChange) => commandManager.subscribe(onStoreChange),
    () => commandManager.getSnapshot()
  );

  useEffect(() => {
    commandManager.setScope(viewMode);
  }, [viewMode, commandManager]);

  // Lifted UI interaction states for cross-view persistence & undoability
  const [flowExpandedCategories, setFlowExpandedCategories] = useState<Map<string, Set<string>>>(new Map());
  const [flowExpandedCards, setFlowExpandedCards] = useState<Set<string>>(new Set());
  const [flowVisibleEdgeTypes, setFlowVisibleEdgeTypes] = useState<Record<EdgeCategory, boolean>>({
    library: true,
    service_call: true,
    database: true,
    messaging: true,
  });
  const [collapsedLayers, setCollapsedLayers] = useState<Set<string>>(new Set());

  const workspaceRootRef = useRef<string>('');

  const sendWsMessage = useCallback((msg: WebSocketMessage) => {
    const sent = webviewTransport.send(msg);
    if (sent) {
      logToExtension('INFO', `Sending WS message '${msg.type}' (${msg.requestId || 'no-id'})`);
    } else {
      logToExtension('WARN', `Cannot send '${msg.type}': WebSocket is not open (state: ${webviewTransport.getConnectionState()})`);
    }
  }, []);

  const fetchLightweightProjects = useCallback(() => {
    const base = serverHttpUrlRef.current || webviewTransport.getHttpUrl();
    if (!base) return;
    fetch(`${base}/api/projects`)
      .then((res) => (res.ok ? res.json() : null))
      .then((names: unknown) => {
        if (!Array.isArray(names) || names.length === 0) return;
        const clean = names.filter((x): x is string => typeof x === 'string' && x.trim().length > 0);
        if (clean.length > 0) {
          setAllProjects((prev) => (prev.length === 0 ? clean : prev));
          setSelectedProject((prev) => (prev ? prev : clean[0]));
        }
      })
      .catch(() => {});
  }, []);

  const requestDependencies = useCallback((projectName?: string) => {
    const req: WebSocketMessage<GetDependenciesRequest> = {
      type: 'GET_DEPENDENCIES_REQUEST',
      requestId: `req_dep_${Date.now()}`,
      payload: {
        projectName,
        includeIncoming: true,
        includeOutgoing: true,
      },
    };
    sendWsMessage(req);
  }, [sendWsMessage]);

  const requestArchitecture = useCallback((opts?: { force?: boolean }) => {
    const lim = graphLimitsRef.current;
    const req: WebSocketMessage<GetArchitectureRequest> = {
      type: 'GET_ARCHITECTURE_REQUEST',
      requestId: `req_arch_${Date.now()}`,
      payload: {
        format: 'graph',
        includeLibraries: true,
        maxNodes: lim.maxNodes,
        maxEdges: lim.maxEdges,
        ...(opts?.force ? { force: true } : {}),
      },
    };
    sendWsMessage(req);
  }, [sendWsMessage]);

  const requestContexts = useCallback((opts?: { force?: boolean }) => {
    const lim = graphLimitsRef.current;
    const req: WebSocketMessage = {
      type: 'GET_VIEW_REQUEST',
      requestId: `req_view_contexts_${Date.now()}`,
      payload: {
        view: 'contexts',
        includeLibraries: true,
        maxNodes: lim.maxNodes,
        maxEdges: lim.maxEdges,
        ...(opts?.force ? { force: true } : {}),
      },
    };
    sendWsMessage(req);
  }, [sendWsMessage]);

  const requestC1 = useCallback((opts?: { force?: boolean }) => {
    const lim = graphLimitsRef.current;
    const req: WebSocketMessage = {
      type: 'GET_VIEW_REQUEST',
      requestId: `req_view_c1_${Date.now()}`,
      payload: {
        view: 'c1',
        includeLibraries: true,
        maxNodes: lim.maxNodes,
        maxEdges: lim.maxEdges,
        ...(opts?.force ? { force: true } : {}),
      },
    };
    sendWsMessage(req);
  }, [sendWsMessage]);

  const requestLayers = useCallback(() => {
    const req: WebSocketMessage = {
      type: 'GET_VIEW_REQUEST',
      requestId: `req_view_layers_${Date.now()}`,
      payload: { view: 'layers', includeLibraries: true },
    };
    sendWsMessage(req);
  }, [sendWsMessage]);

  const domainTypeFiltersRef = useRef<{ hiddenTypes: string[]; groupedTypes: string[] }>({
    hiddenTypes: [],
    groupedTypes: [],
  });

  const requestDomain = useCallback(
    (opts?: {
      clusterMode?: 'off' | 'role' | 'domain' | null;
      clustered?: boolean | null;
      expandedClusters?: string[];
      force?: boolean;
      hiddenTypes?: string[];
      groupedTypes?: string[];
    }) => {
      const lim = graphLimitsRef.current;
      const effMode: 'off' | 'role' | 'domain' | null =
        opts && 'clusterMode' in opts
          ? (opts.clusterMode ?? null)
          : opts && 'clustered' in opts
            ? opts.clustered === true
              ? 'role'
              : opts.clustered === false
                ? 'off'
                : null
            : clusterModeOverrideRef.current;
      const effExpanded = opts?.expandedClusters ?? expandedClustersRef.current;
      const effHiddenTypes = opts?.hiddenTypes ?? domainTypeFiltersRef.current.hiddenTypes;
      const effGroupedTypes = opts?.groupedTypes ?? domainTypeFiltersRef.current.groupedTypes;
      const payload: Record<string, unknown> = {
        view: 'domain',
        includeLibraries: true,
        maxNodes: lim.maxNodes,
        maxEdges: lim.maxEdges,
      };
      if (effMode !== null) {
        payload.clusterMode = effMode;
        payload.clustered = effMode !== 'off';
      }
      if (effMode !== 'off' && effExpanded && effExpanded.length > 0) {
        payload.expandedClusters = effExpanded;
      }
      if (effHiddenTypes.length > 0) {
        payload.hiddenTypes = effHiddenTypes;
      }
      if (effGroupedTypes.length > 0) {
        payload.groupedTypes = effGroupedTypes;
      }
      if (opts?.force) {
        payload.force = true;
      }
      const req: WebSocketMessage = {
        type: 'GET_VIEW_REQUEST',
        requestId: `req_view_domain_${effMode ?? 'auto'}_${Date.now()}`,
        payload,
      };
      sendWsMessage(req);
    },
    [sendWsMessage]
  );

  const requestActiveViewData = useCallback(
    (mode: ViewMode) => {
      if (SELF_LOADING_VIEW_MODES.has(mode)) {
        return;
      }
      if (mode === 'layers') {
        requestLayers();
        fetchLightweightProjects();
      } else if (mode === 'semantic' || mode === 'matrix') {
        requestDomain();
      } else if (mode === 'c1') {
        requestC1();
        fetchLightweightProjects();
      } else if (mode === 'contexts') {
        requestContexts();
        fetchLightweightProjects();
      } else if (mode === 'flow') {
        requestDependencies(selectedProjectRef.current || undefined);
      } else {
        // 'full' | 'mermaid'
        requestArchitecture();
        fetchLightweightProjects();
      }
    },
    [requestLayers, requestDomain, requestC1, requestContexts, requestDependencies, requestArchitecture, fetchLightweightProjects]
  );

  const handleSetClusterMode = useCallback(
    (mode: 'off' | 'role' | 'domain') => {
      setClusterModeOverride(mode);
      clusterModeOverrideRef.current = mode;
      setExpandedClusters([]);
      expandedClustersRef.current = [];
      requestDomain({ clusterMode: mode, expandedClusters: [] });
    },
    [requestDomain]
  );

  const handleToggleClusterMode = useCallback(() => {
    const activeMode =
      (domainGraph?.metadata?.clusterMode as 'off' | 'role' | 'domain' | undefined) ||
      (domainGraph?.metadata?.isClustered === 'true' || domainGraph?.metadata?.clustered === 'true'
        ? 'role'
        : 'off');
    handleSetClusterMode(activeMode === 'off' ? 'role' : 'off');
  }, [domainGraph, handleSetClusterMode]);

  const handleExpandCluster = useCallback(
    (clusterId: string) => {
      const cleanId = clusterId.replace(/^cluster:/i, '').replace(/^subcluster:/i, '').trim();
      if (!cleanId) return;
      const activeMode =
        clusterModeOverrideRef.current ||
        (domainGraph?.metadata?.clusterMode as 'off' | 'role' | 'domain' | undefined) ||
        'role';
      const prev = expandedClustersRef.current;
      if (prev.some((x) => x.toLowerCase() === cleanId.toLowerCase())) return;
      const next = [...prev, cleanId];
      expandedClustersRef.current = next;
      setExpandedClusters(next);
      requestDomain({ clusterMode: activeMode === 'off' ? 'role' : activeMode, expandedClusters: next });
    },
    [domainGraph, requestDomain]
  );

  const handleCollapseCluster = useCallback(
    (clusterId: string) => {
      const cleanId = clusterId.replace(/^cluster:/i, '').replace(/^subcluster:/i, '').trim().toLowerCase();
      if (!cleanId) return;
      const activeMode =
        clusterModeOverrideRef.current ||
        (domainGraph?.metadata?.clusterMode as 'off' | 'role' | 'domain' | undefined) ||
        'role';
      const prev = expandedClustersRef.current;
      const next = prev.filter((x) => {
        const lx = x.toLowerCase();
        return lx !== cleanId && !lx.startsWith(`${cleanId}-`) && !lx.startsWith(`${cleanId}:`);
      });
      expandedClustersRef.current = next;
      setExpandedClusters(next);
      requestDomain({ clusterMode: activeMode === 'off' ? 'role' : activeMode, expandedClusters: next });
    },
    [domainGraph, requestDomain]
  );

  const handleCollapseAllClusters = useCallback(() => {
    const activeMode =
      clusterModeOverrideRef.current ||
      (domainGraph?.metadata?.clusterMode as 'off' | 'role' | 'domain' | undefined) ||
      'role';
    setExpandedClusters([]);
    expandedClustersRef.current = [];
    requestDomain({ clusterMode: activeMode === 'off' ? 'role' : activeMode, expandedClusters: [] });
  }, [domainGraph, requestDomain]);

  const handleSaveAiSettings = useCallback((settings: AiSettings) => {
    setAiSettings(settings);
    if (vscodeApi) {
      vscodeApi.postMessage({ type: 'SAVE_AI_SETTINGS', settings });
    }
  }, []);

  const handleTestAiConnection = useCallback((settings: AiSettings) => {
    setIsTestingAi(true);
    setTestAiResult(null);
    if (vscodeApi) {
      vscodeApi.postMessage({ type: 'TEST_AI_CONNECTION', settings });
    }
  }, []);

  const handleSaveExtensionSettings = useCallback((settings: ExtensionGeneralSettings) => {
    setExtensionSettings(settings);
    if (vscodeApi) {
      vscodeApi.postMessage({ type: 'SAVE_EXTENSION_SETTINGS', settings });
    }
  }, []);

  const handleFetchOpenAiModels = useCallback((endpoint: string, apiKey: string) => {
    setIsFetchingModels(true);
    setFetchModelsError(null);
    if (vscodeApi) {
      vscodeApi.postMessage({ type: 'FETCH_OPENAI_MODELS', endpoint, apiKey });
    }
  }, []);

  const handleRefreshAiBackends = useCallback(() => {
    if (vscodeApi) {
      vscodeApi.postMessage({ type: 'GET_AI_SETTINGS' });
    }
  }, []);

  const handleSetDomainOverride = useCallback(
    (serviceName: string, domain: string, context?: string, reset?: boolean) => {
      logToExtension(
        'INFO',
        `Setting domain override: service=${serviceName}, domain=${domain}, context=${context}, reset=${reset}`
      );
      sendWsMessage({
        type: 'SET_DOMAIN_OVERRIDE_REQUEST',
        requestId: `req_override_${Date.now()}`,
        payload: {
          serviceName,
          domain: reset ? undefined : domain,
          context: reset ? undefined : context,
          removeOverride: !!reset,
        },
      });
    },
    [sendWsMessage]
  );

  const viewModeRef = useRef<ViewMode>(viewMode);
  viewModeRef.current = viewMode;
  const settingsReturnViewRef = useRef<ViewMode>('contexts');

  const selectedProjectRef = useRef<string>(selectedProject);
  selectedProjectRef.current = selectedProject;

  const fullGraphRef = useRef<GraphData | null>(null);
  fullGraphRef.current = fullGraph;

  const c1GraphRef = useRef<GraphData | null>(null);
  c1GraphRef.current = c1Graph;

  const layersGraphRef = useRef<GraphData | null>(null);
  layersGraphRef.current = layersGraph;

  const domainGraphRef = useRef<GraphData | null>(null);
  domainGraphRef.current = domainGraph;

  const flowGraphRef = useRef<GraphData | null>(null);
  flowGraphRef.current = flowGraph;

  const contextsGraphRef = useRef<GraphData | null>(null);
  contextsGraphRef.current = contextsGraph;

  const allProjectsRef = useRef<string[]>(allProjects);
  allProjectsRef.current = allProjects;

  // Command Action Handlers
  const handleViewModeChange = useCallback(
    (targetMode: ViewMode) => {
      if (viewModeRef.current === targetMode) return;
      if (targetMode === 'semantic' || targetMode === 'contexts') {
        setSelectedDrawerNode(null);
      }
      if (targetMode === 'settings' && viewModeRef.current !== 'settings') {
        settingsReturnViewRef.current = viewModeRef.current;
      }
      setViewMode(targetMode);
      viewModeRef.current = targetMode;
      commandManager.setScope(targetMode);

      if (vscodeApi) {
        try {
          const current = vscodeApi.getState() || {};
          vscodeApi.setState({ ...current, viewMode: targetMode });
        } catch {}
      }

      const isUnloaded = (g: GraphData | null) =>
        !g || (g.nodes?.length === 0 && !isServerGraphTooLarge(g));

      if (targetMode === 'flow') {
        if (!flowGraphRef.current) {
          requestDependencies(selectedProjectRef.current || undefined);
        }
      } else if (targetMode === 'contexts') {
        if (isUnloaded(contextsGraphRef.current)) {
          requestContexts();
        }
      } else if (targetMode === 'layers') {
        if (isUnloaded(layersGraphRef.current)) {
          requestLayers();
        }
      } else if (targetMode === 'semantic' || targetMode === 'matrix') {
        if (isUnloaded(domainGraphRef.current)) {
          requestDomain();
        }
      } else if (targetMode === 'c1') {
        if (isUnloaded(c1GraphRef.current)) {
          requestC1();
        }
        fetchLightweightProjects();
      } else if (targetMode === 'settings') {
        if (vscodeApi) {
          vscodeApi.postMessage({ type: 'GET_AI_SETTINGS' });
        }
      } else if (SELF_LOADING_VIEW_MODES.has(targetMode)) {
        // Self-loading views fetch their own scoped data over HTTP without pulling full architecture.
      } else if (isUnloaded(fullGraphRef.current)) {
        requestArchitecture();
        fetchLightweightProjects();
      }
    },
    [commandManager, requestDependencies, requestArchitecture, requestContexts, requestLayers, requestDomain, requestC1, fetchLightweightProjects]
  );

  const handleSelectProject = useCallback(
    (targetProject: string, targetMode: ViewMode = 'flow') => {
      const prevProject = selectedProjectRef.current;
      if (prevProject === targetProject && viewModeRef.current === targetMode) return;
      if (viewModeRef.current !== targetMode) {
        if (targetMode === 'settings' && viewModeRef.current !== 'settings') {
        settingsReturnViewRef.current = viewModeRef.current;
      }
      setViewMode(targetMode);
        viewModeRef.current = targetMode;
        commandManager.setScope(targetMode);
      }
      setSelectedProject(targetProject);
      selectedProjectRef.current = targetProject;

      if (vscodeApi) {
        try {
          const current = vscodeApi.getState() || {};
          vscodeApi.setState({ ...current, viewMode: targetMode, selectedProject: targetProject });
        } catch {}
      }

      const cmd = new SelectProjectCommand(
        prevProject,
        targetProject,
        setSelectedProject,
        (p) => requestDependencies(p)
      );
      commandManager.executeCommand(cmd);
    },
    [commandManager, requestDependencies]
  );

  const handleDrillDownToFlow = useCallback(
    (targetProject: string) => {
      if (vscodeApi) {
        vscodeApi.postMessage({
          type: 'OPEN_VIEW',
          viewMode: 'flow',
          project: targetProject,
        });
      } else {
        handleSelectProject(targetProject, 'flow');
      }
    },
    [handleSelectProject]
  );

  const handleOpenProjectMap = useCallback(
    (targetProject: string) => {
      if (vscodeApi) {
        vscodeApi.postMessage({ type: 'OPEN_VIEW', viewMode: 'project', project: targetProject });
      } else {
        handleProjectMapProjectChange(targetProject);
        handleViewModeChange('project');
      }
    },
    [handleProjectMapProjectChange, handleViewModeChange]
  );

  const handleOpenNodeGrid = useCallback(() => {
    setGridCategory({ kind: 'Project', layerTitle: 'Projects' });
    handleViewModeChange('grid');
  }, [handleViewModeChange]);

  // Re-fetch active WS view if user changes codeExplorer.graph.maxNodes/maxEdges in VS Code Settings
  const prevLimitsKeyRef = useRef<string>(`${graphLimits.maxNodes}:${graphLimits.maxEdges}`);
  useEffect(() => {
    const key = `${graphLimits.maxNodes}:${graphLimits.maxEdges}`;
    if (prevLimitsKeyRef.current === key) return;
    prevLimitsKeyRef.current = key;
    if (connectionStatus === 'connected') {
      requestActiveViewData(viewModeRef.current);
    }
  }, [graphLimits.maxNodes, graphLimits.maxEdges, connectionStatus, requestActiveViewData]);

  const singleCodeProject = useMemo(() => {
    const meta = domainGraph?.metadata as Record<string, string | undefined> | undefined;
    if (
      meta?.isClustered === 'true' ||
      meta?.clustered === 'true' ||
      meta?.clusterMode === 'domain' ||
      meta?.clusterMode === 'role'
    ) {
      return null;
    }
    const nodes = domainGraph?.nodes ?? [];
    if (
      nodes.some(
        (n) =>
          n.properties?.is_cluster === 'true' ||
          n.properties?.is_group === 'true' ||
          n.kind === 'Cluster'
      )
    ) {
      return null;
    }
    if (allProjects.length > 1) return null;
    const names = new Set(
      nodes
        .filter(
          (n) =>
            isProjectKind(n.kind) &&
            n.properties?.is_cluster !== 'true' &&
            n.kind !== 'TestSuite' &&
            n.properties?.role !== 'Test' &&
            n.properties?.is_test !== 'true'
        )
        .map((n) => n.name)
    );
    return names.size === 1 ? [...names][0] : null;
  }, [domainGraph, allProjects]);

  const handleToggleShowTests = useCallback(() => {
    const cmd = new ToggleShowTestsCommand(showTests, !showTests, setShowTests);
    commandManager.executeCommand(cmd);
  }, [showTests, commandManager]);

  const handleToggleGroupLayers = useCallback(() => {
    const cmd = new ToggleGroupLayersCommand(groupLayers, !groupLayers, setGroupLayers);
    commandManager.executeCommand(cmd);
  }, [groupLayers, commandManager]);

  const handleToggleFlowEdgeType = useCallback(
    (cat: EdgeCategory) => {
      const nextTypes = {
        ...flowVisibleEdgeTypes,
        [cat]: !flowVisibleEdgeTypes[cat],
      };
      const cmd = new ToggleFlowEdgeTypeCommand(
        cat,
        flowVisibleEdgeTypes,
        nextTypes,
        setFlowVisibleEdgeTypes
      );
      commandManager.executeCommand(cmd);
    },
    [flowVisibleEdgeTypes, commandManager]
  );

  const handleToggleFlowCategory = useCallback(
    (projectName: string, category: string, projectId?: string, currentlyActive?: boolean) => {
      const prevCategories = new Map(flowExpandedCategories);
      const nextCategories = new Map(flowExpandedCategories);

      const isRoot =
        selectedProject &&
        (projectName.toLowerCase() === selectedProject.toLowerCase() ||
          (projectId && projectId.toLowerCase().includes(selectedProject.toLowerCase())));

      const existingActive =
        nextCategories.get(projectName) ||
        nextCategories.get(projectName.toLowerCase()) ||
        (projectId ? nextCategories.get(projectId) || nextCategories.get(projectId.toLowerCase()) : undefined);

      const currentActive =
        existingActive !== undefined
          ? existingActive
          : isRoot
          ? new Set<string>(['callsOut', 'acceptsIn', 'libsOut', 'libsIn', 'dbOut', 'messagesOut', 'messagesIn'])
          : new Set<string>();

      const updated = new Set(currentActive);
      const isExpanding = currentlyActive !== undefined ? !currentlyActive : !updated.has(category);
      if (isExpanding) {
        updated.add(category);
      } else {
        updated.delete(category);
      }

      nextCategories.set(projectName, updated);
      nextCategories.set(projectName.toLowerCase(), updated);
      if (projectId) {
        nextCategories.set(projectId, updated);
        nextCategories.set(projectId.toLowerCase(), updated);
      }

      const prevCards = new Set(flowExpandedCards);
      const nextCards = new Set(flowExpandedCards);
      nextCards.add(projectName);
      if (projectId) nextCards.add(projectId);

      const cmd = new ToggleFlowCategoryCommand(
        projectName,
        category,
        isExpanding,
        prevCategories,
        nextCategories,
        prevCards,
        nextCards,
        setFlowExpandedCategories,
        setFlowExpandedCards
      );
      commandManager.executeCommand(cmd);
    },
    [flowExpandedCategories, flowExpandedCards, selectedProject, commandManager]
  );

  const handleToggleFlowCardExpand = useCallback(
    (projectName: string, projectId?: string) => {
      const prevCards = new Set(flowExpandedCards);
      const nextCards = new Set(flowExpandedCards);
      const isExp = nextCards.has(projectName) || (projectId ? nextCards.has(projectId) : false);

      if (isExp) {
        nextCards.delete(projectName);
        if (projectId) nextCards.delete(projectId);
      } else {
        nextCards.add(projectName);
        if (projectId) nextCards.add(projectId);
      }

      const cmd = new ToggleFlowCardExpandCommand(
        projectName,
        !isExp,
        prevCards,
        nextCards,
        setFlowExpandedCards
      );
      commandManager.executeCommand(cmd);
    },
    [flowExpandedCards, commandManager]
  );

  const handleResetFlowLevels = useCallback(() => {
    if (!selectedProject) return;
    const allCats = new Set<string>([
      'callsOut',
      'acceptsIn',
      'libsOut',
      'libsIn',
      'dbOut',
      'messagesOut',
      'messagesIn',
    ]);
    const prevCats = new Map(flowExpandedCategories);
    const nextCats = new Map<string, Set<string>>();
    nextCats.set(selectedProject, allCats);
    nextCats.set(selectedProject.toLowerCase(), allCats);

    const prevCards = new Set(flowExpandedCards);
    const nextCards = new Set<string>([selectedProject]);

    const cmd = new ResetFlowLevelsCommand(
      prevCats,
      nextCats,
      prevCards,
      nextCards,
      setFlowExpandedCategories,
      setFlowExpandedCards
    );
    commandManager.executeCommand(cmd);
  }, [selectedProject, flowExpandedCategories, flowExpandedCards, commandManager]);

  const handleToggleLayerCollapse = useCallback(
    (layerId: string) => {
      const prevCollapsed = new Set(collapsedLayers);
      const nextCollapsed = new Set(collapsedLayers);
      const isCollapsing = !nextCollapsed.has(layerId);
      if (isCollapsing) {
        nextCollapsed.add(layerId);
      } else {
        nextCollapsed.delete(layerId);
      }

      const cmd = new ToggleLayerCollapseCommand(
        layerId,
        layerId,
        isCollapsing,
        prevCollapsed,
        nextCollapsed,
        setCollapsedLayers
      );
      commandManager.executeCommand(cmd);
    },
    [collapsedLayers, commandManager]
  );

  const handleSelectDrawerNode = useCallback(
    (node: GraphNode | null) => {
      if (selectedDrawerNode === node) return;
      const cmd = new SelectDrawerNodeCommand(
        selectedDrawerNode,
        node,
        setSelectedDrawerNode
      );
      commandManager.executeCommand(cmd);

      if (vscodeApi && node) {
        vscodeApi.postMessage({
          type: 'NODE_SELECTED',
          nodeId: node.id,
          name: node.name,
          kind: node.kind,
        });
      }
    },
    [selectedDrawerNode, commandManager]
  );

  useEffect(() => {
    setDrawerUsagesFilter('');
    if (!selectedDrawerNode) {
      setDrawerUsages(null);
      setDrawerUsagesLoading(false);
      return;
    }

    const isSyntheticGroup = /^(cluster|subcluster|group):/i.test(selectedDrawerNode.id || '');
    const isResourceNode =
      !isSyntheticGroup &&
      ['database', 'topic', 'cloudservice'].includes(selectedDrawerNode.kind?.toLowerCase() || '');
    if (!isResourceNode) {
      setDrawerUsages(null);
      setDrawerUsagesLoading(false);
      return;
    }

    // 1. Initial local graph usages
    const localUsages: Array<{
      sourceId: string;
      sourceName: string;
      sourceKind: string;
      relationship: string;
      filePath?: string;
      lineStart?: number;
      serviceName?: string;
    }> = [];
    const seen = new Set<string>();

    const checkEdges = (edges?: Array<{ source: string; target: string; kind?: string }>, nodes?: GraphNode[]) => {
      if (!edges) return;
      const nodeById = new Map<string, GraphNode>();
      if (nodes) {
        for (const n of nodes) {
          nodeById.set(n.id, n);
        }
      }
      for (const e of edges) {
        let otherId: string | null = null;
        const sId = selectedDrawerNode.id.toLowerCase();
        const sName = selectedDrawerNode.name.toLowerCase();
        const tLower = (e.target || '').toLowerCase();
        const srcLower = (e.source || '').toLowerCase();

        if (tLower === sId || tLower === sName || tLower.endsWith(`:${sName}`) || tLower.endsWith(`:${sId}`)) {
          otherId = e.source;
        } else if (srcLower === sId || srcLower === sName || srcLower.endsWith(`:${sName}`) || srcLower.endsWith(`:${sId}`)) {
          otherId = e.target;
        }
        if (otherId && otherId !== selectedDrawerNode.id) {
          const otherNode = nodeById.get(otherId);
          const key = `${otherId}:${e.kind || 'USES'}`;
          if (!seen.has(key)) {
            seen.add(key);
            localUsages.push({
              sourceId: otherId,
              sourceName: otherNode?.displayName || otherNode?.name || otherId,
              sourceKind: otherNode?.kind || 'Node',
              relationship: e.kind || 'USES',
              filePath: otherNode?.filePath,
              lineStart: otherNode?.lineStart,
            });
          }
        }
      }
    };

    checkEdges(fullGraph?.edges, fullGraph?.nodes);
    checkEdges(flowGraph?.edges, flowGraph?.nodes);
    setDrawerUsages(localUsages);

    // 2. Fetch comprehensive code-level usages from server /api/nodes/usages?id=...
    let baseUrl = serverHttpUrl;
    if (!baseUrl && typeof window !== 'undefined' && window.__CE_CONFIG__?.wsUrl) {
      baseUrl = window.__CE_CONFIG__.wsUrl.replace(/^ws:\/\//, 'http://').replace(/^wss:\/\//, 'https://').replace(/\/ws$/, '');
    }

    if (!baseUrl) return;

    let isCancelled = false;
    setDrawerUsagesLoading(true);

    const fetchUsages = async () => {
      try {
        const res = await fetch(`${baseUrl}/api/nodes/usages?id=${encodeURIComponent(selectedDrawerNode.id)}`);
        if (!res.ok) return;
        const data = await res.json();
        if (isCancelled) return;
        if (Array.isArray(data.usages) && data.usages.length > 0) {
          setDrawerUsages(data.usages);
        }
      } catch (err) {
        console.warn('[App] Failed to fetch node usages:', err);
      } finally {
        if (!isCancelled) {
          setDrawerUsagesLoading(false);
        }
      }
    };

    fetchUsages();

    return () => {
      isCancelled = true;
    };
  }, [selectedDrawerNode, serverHttpUrl, fullGraph, flowGraph]);

  const filteredDrawerUsages = useMemo(() => {
    if (!drawerUsages) return null;
    if (!drawerUsagesFilter.trim()) return drawerUsages;
    const q = drawerUsagesFilter.toLowerCase();
    return drawerUsages.filter(
      (u) =>
        u.sourceName.toLowerCase().includes(q) ||
        (u.filePath && u.filePath.toLowerCase().includes(q)) ||
        (u.sourceKind && u.sourceKind.toLowerCase().includes(q)) ||
        (u.relationship && u.relationship.toLowerCase().includes(q))
    );
  }, [drawerUsages, drawerUsagesFilter]);

  // Keyboard shortcut listener for Undo / Redo (Ctrl+Z, Ctrl+Y, Ctrl+Shift+Z, Alt+Left, Alt+Right)
  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const isInput =
        target &&
        (target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          target.isContentEditable);

      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'z') {
        if (isInput) return; // Allow native undo inside input/textarea
        e.preventDefault();
        if (e.shiftKey) {
          commandManager.redo();
        } else {
          commandManager.undo();
        }
      } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'y') {
        if (isInput) return;
        e.preventDefault();
        commandManager.redo();
      } else if (e.altKey && e.key === 'ArrowLeft') {
        e.preventDefault();
        commandManager.undo();
      } else if (e.altKey && e.key === 'ArrowRight') {
        e.preventDefault();
        commandManager.redo();
      }
    };

    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [commandManager]);

  const handleOpenFile = useCallback((filePath: string, lineStart?: number) => {
    if (vscodeApi) {
      vscodeApi.postMessage({
        type: 'OPEN_FILE',
        filePath,
        lineStart,
      });
    }
  }, []);

  const handleRunCypher = useCallback(() => {
    if (!cypherQuery.trim()) return;
    const req: WebSocketMessage<ExecuteCypherRequest> = {
      type: 'EXECUTE_CYPHER_REQUEST',
      requestId: `req_cypher_${Date.now()}`,
      payload: { query: cypherQuery.trim() },
    };
    sendWsMessage(req);
  }, [cypherQuery, sendWsMessage]);

  const handleWsMessage = useCallback(
    (msg: WebSocketMessage) => {
      try {
        switch (msg.type) {
          case 'HANDSHAKE_RESPONSE': {
            const resp = msg.payload as HandshakeResponse;
            logToExtension(
              'INFO',
              `Handshake successful: server v${resp.serverVersion}, nodes=${resp.totalNodes}, edges=${resp.totalEdges}, schemaOutdated=${resp.isSchemaOutdated}, isScanning=${resp.isScanning}`
            );
            setGraphStats({ totalNodes: resp.totalNodes, totalEdges: resp.totalEdges, serverVersion: resp.serverVersion });

            if (resp.isScanning) {
              setIsScanning(true);
              if (resp.scanProgress) {
                setScanProgress(resp.scanProgress);
              } else if (resp.isMigrating) {
                setScanProgress({
                  phase: 'Indexing',
                  stage: 'migration',
                  isMigrating: true,
                  percentage: 2,
                  currentFile: 'Migrating graph database schema...',
                  message: 'Migrating graph database schema...',
                });
              }
            } else if (resp.isSchemaOutdated) {
              logToExtension(
                'WARN',
                `Database schema is outdated (v${resp.schemaVersion ?? 1} < v${resp.currentSchemaVersion ?? 6}). Prompting user to convert schema...`
              );
              setActiveError({
                code: 'SCHEMA_OUTDATED',
                message: `Database schema version is outdated (v${resp.schemaVersion ?? 1} < v${resp.currentSchemaVersion ?? 6}). Convert the database schema to v${resp.currentSchemaVersion ?? 6} or rebuild the graph.`,
                timestamp: Date.now(),
              });
            } else {
              // Fetch ONLY the data required for the active view (avoids startup request storm on 600+ project workspaces)
              requestActiveViewData(viewModeRef.current);
            }
            break;
          }

          case 'SCAN_PROGRESS_EVENT': {
            const scanEv = msg.payload as ScanProgressEvent;
            logToExtension('INFO', `Scan progress: phase=${scanEv.phase}, stage=${scanEv.stage || ''}, percent=${scanEv.percentage}%`);
            setScanProgress(scanEv);
            if (scanEv.phase === 'Starting' || scanEv.phase === 'Indexing') {
              setIsScanning(true);
              const stagePrefix =
                scanEv.isMigrating || scanEv.stage === 'migration'
                  ? 'Migrating DB'
                  : scanEv.stage === 'discovery'
                    ? 'Discovering'
                    : scanEv.stage === 'layer1'
                      ? 'Topology'
                      : scanEv.stage === 'layer2'
                        ? 'Projects'
                        : scanEv.stage === 'layer3_4'
                          ? 'Parsing'
                          : scanEv.stage === 'layer5'
                            ? 'Linking'
                            : scanEv.stage === 'persist'
                              ? 'Saving'
                              : 'Scanning';
              vscodeApi?.postMessage({
                type: 'SCAN_STATUS_UPDATE',
                isScanning: true,
                scanLabel: `${stagePrefix} ${Math.round(scanEv.percentage || 0)}%…`,
              });
            } else if (scanEv.phase === 'Completed') {
              setIsScanning(false);
              vscodeApi?.postMessage({ type: 'SCAN_STATUS_UPDATE', isScanning: false });
              setActiveError((prev) => (prev?.code === 'SCHEMA_OUTDATED' ? null : prev));
              if (scanEv.totalFiles) {
                setGraphStats((prev) => ({ totalNodes: scanEv.totalFiles || prev?.totalNodes || 0, totalEdges: prev?.totalEdges || 0, serverVersion: prev?.serverVersion }));
              }
              // Auto-refresh active view only
              requestActiveViewData(viewModeRef.current);
            } else if (scanEv.phase === 'Failed') {
              setIsScanning(false);
              vscodeApi?.postMessage({ type: 'SCAN_STATUS_UPDATE', isScanning: false });
              setScanNotification({ type: 'error', text: scanEv.currentFile || 'Scan failed' });
              setTimeout(() => setScanNotification(null), 7000);
            }
            break;
          }

          case 'ERROR_RESPONSE': {
            const err = msg.payload as ErrorResponse;
            logToExtension('ERROR', `Server error [${err.code}]: ${err.message}`);
            setActiveError({
              code: err.code || 'ERROR',
              message: err.message || 'An unexpected error occurred',
              details: err.details,
              timestamp: Date.now(),
            });
            setShowErrorDetails(false);
            if (vscodeApi) {
              vscodeApi.postMessage({
                type: 'SHOW_ERROR',
                message: err.message,
                details: err.details,
              });
            }
            break;
          }

          case 'GET_VIEW_RESPONSE':
          case 'QUERY_RESPONSE': {
            const resp = msg.payload as QueryResponse;
            if (resp.success && resp.graph) {
              const nodeCount = resp.graph.nodes?.length || 0;
              const edgeCount = resp.graph.edges?.length || 0;
              const isContexts = msg.requestId?.startsWith('req_view_contexts') || resp.graph.metadata?.view === 'BoundedContexts' || resp.graph.metadata?.graphType === 'contexts';
              const isLayers = msg.requestId?.startsWith('req_view_layers') || resp.graph.metadata?.view === 'Tiers' || resp.graph.metadata?.graphType === 'tiers';
              const isDomain =
                msg.requestId?.startsWith('req_view_domain') ||
                msg.requestId?.startsWith('req_view_clusters') ||
                resp.graph.metadata?.view === 'DomainMap' ||
                resp.graph.metadata?.graphType === 'domain';
              const isC1 = msg.requestId?.startsWith('req_view_c1');
              const isArch = msg.requestId?.startsWith('req_arch') || resp.graph.metadata?.graphType === 'architecture';
              const isFlow = msg.requestId?.startsWith('req_dep') || resp.graph.metadata?.graphType === 'flow';
              const hasColumns = resp.graph.nodes?.some((n) => n.properties?.column);
              const isFlowGraph = isFlow || (!isArch && !isContexts && !isLayers && !isDomain && hasColumns);
              logToExtension('INFO', `Query response received: ${nodeCount} nodes, ${edgeCount} edges (type=${isContexts ? 'contexts' : isLayers ? 'layers' : isDomain ? 'domain' : isC1 ? 'c1' : isFlowGraph ? 'flow' : 'architecture'})`);
              if (isContexts) {
                setContextsGraph(resp.graph);
              } else if (isLayers) {
                setLayersGraph(resp.graph);
              } else if (isDomain) {
                setDomainGraph(resp.graph);
              } else if (isC1) {
                setC1Graph(resp.graph);
              } else if (isFlowGraph) {
                setFlowGraph(resp.graph);
                const metadata = resp.graph.metadata;
                if (metadata?.selectedProject) {
                  const sp = metadata.selectedProject;
                  setSelectedProject(sp);
                }
                if (metadata?.allProjects) {
                  try {
                    const parsed = JSON.parse(metadata.allProjects) as string[];
                    const seen = new Set<string>();
                    const unique: string[] = [];
                    for (const p of parsed) {
                      if (!p) continue;
                      const lower = p.toLowerCase();
                      if (!seen.has(lower)) {
                        seen.add(lower);
                        unique.push(p);
                      }
                    }
                    setAllProjects(unique);
                  } catch {}
                }
                if (metadata?.projectPaths) {
                  try {
                    const parsedPaths = JSON.parse(metadata.projectPaths) as Record<string, string>;
                    setProjectPaths((prev) => ({ ...prev, ...parsedPaths }));
                  } catch {}
                }
              } else {
                setFullGraph(resp.graph);
                const metadata = resp.graph.metadata;
                if (metadata?.projectPaths) {
                  try {
                    const parsedPaths = JSON.parse(metadata.projectPaths) as Record<string, string>;
                    setProjectPaths((prev) => ({ ...prev, ...parsedPaths }));
                  } catch {}
                }
                // Also extract all project names from full architecture if not set
                if (resp.graph.nodes) {
                  const seen = new Set<string>();
                  const projs: string[] = [];
                  const nodePaths: Record<string, string> = {};
                  for (const n of resp.graph.nodes) {
                    if (isProjectKind(n.kind) && Boolean(n.name)) {
                      const lower = n.name.toLowerCase();
                      if (!seen.has(lower)) {
                        seen.add(lower);
                        projs.push(n.name);
                      }
                      const p =
                        n.filePath ||
                        n.properties?.path ||
                        (n.id?.startsWith('ws:p:')
                          ? n.id.substring('ws:p:'.length)
                          : n.id?.startsWith('workspace:project:')
                          ? n.id.substring('workspace:project:'.length)
                          : '');
                      if (p) {
                        nodePaths[n.name] = p;
                      }
                    }
                  }
                  if (Object.keys(nodePaths).length > 0) {
                    setProjectPaths((prev) => ({ ...nodePaths, ...prev }));
                  }
                  projs.sort((a, b) => a.localeCompare(b));
                  if (projs.length > 0) {
                    setAllProjects((prev) => (prev.length === 0 ? projs : prev));
                    setSelectedProject((prev) => (prev ? prev : projs[0]));
                  }
                }
              }
            } else if (!resp.success) {
              const errorMsg = resp.errorMessage || 'Query execution failed';
              const errorDetails = (resp as any).errorDetails;
              logToExtension('ERROR', `Query failed: ${errorMsg}`);
              setActiveError({
                code: 'QUERY_FAILED',
                message: errorMsg,
                details: errorDetails,
                timestamp: Date.now(),
              });
              setShowErrorDetails(false);
              if (vscodeApi) {
                vscodeApi.postMessage({
                  type: 'SHOW_ERROR',
                  message: errorMsg,
                  details: errorDetails,
                });
              }
            }
            break;
          }

          case 'DOMAIN_MUTATION_RESPONSE': {
            const mutResp = msg.payload as { success: boolean; message: string };
            logToExtension('INFO', `Domain mutation response: success=${mutResp?.success}, msg=${mutResp?.message}`);
            if (mutResp?.success) {
              setScanNotification({ type: 'success', text: mutResp.message });
              setTimeout(() => setScanNotification(null), 4000);
              requestArchitecture();
              if (viewModeRef.current === 'contexts') {
                requestContexts();
              }
            } else {
              setScanNotification({ type: 'error', text: mutResp?.message || 'Domain mutation failed' });
              setTimeout(() => setScanNotification(null), 6000);
            }
            break;
          }
        }
      } catch (err: any) {
        logToExtension('ERROR', `Failed to parse WS message: ${err?.message || err}`);
        console.error('Failed to parse WS message:', err);
      }
    },
    [requestActiveViewData, requestArchitecture, requestContexts, sendWsMessage]
  );

  useEffect(() => {
    const unsubMsg = webviewTransport.onMessage(handleWsMessage);
    const unsubState = webviewTransport.onConnectionStateChange((state) => {
      setConnectionStatus(state);
      if (state === 'connected') {
        setActiveError(null);
      } else if (state === 'reconnecting') {
        setActiveError((prev) => (prev?.code === 'CONNECTION_FAILED' ? null : prev));
      }
    });
    const unsubError = webviewTransport.onError(() => {
      setActiveError((prev) => prev ?? {
        code: 'CONNECTION_FAILED',
        message: `Reconnecting to CodeExplorer server at ${webviewTransport.getWsUrl()}...`,
        details: 'The backend process was restarted or stopped. CodeExplorer is retrying automatically in the background.',
        timestamp: Date.now(),
      });
    });

    return () => {
      unsubMsg();
      unsubState();
      unsubError();
    };
  }, [handleWsMessage]);

  const handleUpgradeSchema = useCallback(() => {
    if (connectionStatus !== 'connected' || isScanning) return;
    setActiveError(null);
    setIsScanning(true);
    setScanProgress({ phase: 'Starting', percentage: 10, currentFile: 'Converting database schema...' });
    setScanNotification({ type: 'info', text: 'Converting database schema in background...' });

    sendWsMessage({ type: 'UPGRADE_SCHEMA_REQUEST', requestId: `req_upgrade_schema_${Date.now()}`, payload: {} });
  }, [connectionStatus, isScanning, sendWsMessage]);

  const handleTriggerScan = useCallback((clear: boolean = false) => {
    if (connectionStatus !== 'connected') {
      logToExtension('WARN', 'Cannot trigger scan: not connected to server');
      return;
    }
    if (isScanning) {
      logToExtension('WARN', 'Scan already in progress');
      return;
    }
    setIsScanning(true);
    setScanProgress({ phase: 'Starting', percentage: 0 });
    setScanNotification(null);
    vscodeApi?.postMessage({ type: 'SCAN_STATUS_UPDATE', isScanning: true, explicit: true });
    sendWsMessage({
      type: 'TRIGGER_SCAN_REQUEST',
      requestId: `req_scan_${Date.now()}`,
      payload: {
        targetPath: workspaceRootRef.current,
        clear,
        detail: 'standard',
      } as TriggerScanRequest,
    });
  }, [connectionStatus, isScanning, sendWsMessage]);

  const handleViewModeChangeRef = useRef(handleViewModeChange);
  handleViewModeChangeRef.current = handleViewModeChange;

  const handleSelectProjectRef = useRef(handleSelectProject);
  handleSelectProjectRef.current = handleSelectProject;

  const handleProjectMapProjectChangeRef = useRef(handleProjectMapProjectChange);
  handleProjectMapProjectChangeRef.current = handleProjectMapProjectChange;

  const handleTriggerScanRef = useRef(handleTriggerScan);
  handleTriggerScanRef.current = handleTriggerScan;

  useEffect(() => {
    // Immediate connection if initial configuration has wsUrl
    if (initialConfig?.workspaceRoot) {
      workspaceRootRef.current = initialConfig.workspaceRoot;
      webviewTransport.setWorkspaceRoot(initialConfig.workspaceRoot);
    }
    if (initialConfig?.wsUrl) {
      webviewTransport.connect(initialConfig.wsUrl);
    }

    const handleMessage = (event: MessageEvent) => {
      const msg = event.data;
      switch (msg.type) {
        case 'UPDATE_WS_URL':
          logToExtension('INFO', `Received UPDATE_WS_URL: ${msg.wsUrl}`);
          if (msg.wsUrl) {
            webviewTransport.updateUrls(msg.wsUrl);
          }
          break;

        case 'SERVER_CONFIG':
          logToExtension('INFO', `Received SERVER_CONFIG: wsUrl=${msg.wsUrl}, workspace=${msg.workspaceRoot}, initialViewMode=${msg.initialViewMode}`);
          if (msg.workspaceRoot) {
            workspaceRootRef.current = msg.workspaceRoot;
            webviewTransport.setWorkspaceRoot(msg.workspaceRoot);
          }
          if (msg.wsUrl) {
            webviewTransport.updateUrls(msg.wsUrl);
          }
          if (msg.initialViewMode && msg.initialViewMode !== viewModeRef.current) {
            handleViewModeChangeRef.current(msg.initialViewMode as ViewMode);
          }
          break;

        case 'TRIGGER_SCAN':
          logToExtension('INFO', `Received TRIGGER_SCAN from extension (clear=${Boolean(msg.clear)})`);
          handleTriggerScanRef.current(Boolean(msg.clear));
          break;

        case 'RELOAD_CONTEXTS':
          logToExtension('INFO', 'Received RELOAD_CONTEXTS from extension');
          setContextsGraph(null);
          requestContexts();
          break;

        case 'SET_VIEW_MODE':
          logToExtension('INFO', `Received SET_VIEW_MODE from extension: ${msg.viewMode}`);
          if (msg.viewMode) {
            handleViewModeChangeRef.current(msg.viewMode as ViewMode);
            if (msg.viewMode === 'contexts' && (!contextsGraphRef.current || contextsGraphRef.current.nodes?.length === 0)) {
              requestContexts();
            }
          }
          break;

        case 'OPEN_NODE_GRID':
          logToExtension('INFO', `Received OPEN_NODE_GRID from extension: kind=${msg.kind}, layer=${msg.layerName}, service=${msg.service}`);
          setGridCategory({ kind: msg.kind, layerTitle: msg.layerName, service: msg.service });
          handleViewModeChangeRef.current('grid');
          break;

        case 'SELECT_PROJECT':
          logToExtension('INFO', `Received SELECT_PROJECT from extension: ${msg.project}`);
          if (msg.project && viewModeRef.current === 'project') {
            handleProjectMapProjectChangeRef.current(msg.project);
          } else if (msg.project) {
            handleSelectProjectRef.current(msg.project, 'flow');
          }
          break;

        case 'FOCUS_NODE':
          logToExtension('INFO', `Received FOCUS_NODE from extension: ${msg.nodeId} (${msg.kind})`);
          if (msg.nodeId) {
            const currentGraph = viewModeRef.current === 'flow' ? flowGraphRef.current : fullGraphRef.current;
            const targetNode = currentGraph?.nodes?.find(
              (n) => n.id === msg.nodeId || n.name === msg.nodeId || (msg.nodeId && n.id.includes(msg.nodeId))
            );
            if (targetNode) {
              setSelectedDrawerNode(targetNode);
            }
            const p = allProjectsRef.current.find((name) => msg.nodeId.toLowerCase().includes(name.toLowerCase()));
            if (p) {
              handleSelectProjectRef.current(p, viewModeRef.current === 'flow' ? 'flow' : 'c1');
            }
          }
          break;

        case 'FOCUS_CONTEXT':
          logToExtension('INFO', `Received FOCUS_CONTEXT from extension: contextName=${msg.contextName}, contextId=${msg.contextId}, domainId=${msg.domainId}`);
          handleViewModeChangeRef.current('contexts');
          if (!contextsGraphRef.current || contextsGraphRef.current.nodes?.length === 0) {
            requestContexts();
          }
          setFocusTargetContext({ contextName: msg.contextName, contextId: msg.contextId, domainId: msg.domainId });
          break;

        case 'OPEN_GATE_EDITOR':
          logToExtension('INFO', `Received OPEN_GATE_EDITOR from extension: gateId=${msg.gateId}`);
          handleViewModeChangeRef.current('gate-editor');
          setGateEditorRequest({ gateId: msg.gateId, timestamp: Date.now() });
          break;

        case 'AI_SETTINGS_DATA':
          logToExtension('INFO', 'Received AI_SETTINGS_DATA from extension');
          if (msg.settings) setAiSettings(msg.settings);
          if (Array.isArray(msg.builtinModels)) setBuiltinModels(msg.builtinModels);
          if (Array.isArray(msg.externalModels)) setExternalModels(msg.externalModels);
          if (Array.isArray(msg.backends)) setAiBackends(msg.backends);
          if (msg.extensionSettings) setExtensionSettings(msg.extensionSettings);
          break;

        case 'FETCH_OPENAI_MODELS_RESULT':
          setIsFetchingModels(false);
          if (Array.isArray(msg.models)) setExternalModels(msg.models);
          setFetchModelsError(msg.error || null);
          break;

        case 'TEST_AI_CONNECTION_RESULT':
          logToExtension('INFO', `Received TEST_AI_CONNECTION_RESULT: success=${msg.result?.success}`);
          setIsTestingAi(false);
          setTestAiResult(msg.result || null);
          break;
      }
    };

    window.addEventListener('message', handleMessage);

    // Notify extension host that webview is ready
    if (vscodeApi) {
      vscodeApi.postMessage({ type: 'WEBVIEW_READY' });
    }

    return () => {
      window.removeEventListener('message', handleMessage);
      webviewTransport.close();
    };
  }, [initialConfig]);

  const handleCopyError = useCallback(() => {
    if (!activeError) return;
    const text = `[CodeExplorer Error ${activeError.code || 'ERROR'}]\nMessage: ${activeError.message}\n${activeError.details ? 'Details:\n' + activeError.details : ''}`;
    if (vscodeApi) {
      vscodeApi.postMessage({ type: 'COPY_TO_CLIPBOARD', text });
    } else if (navigator.clipboard) {
      navigator.clipboard.writeText(text);
    }
    setCopiedError(true);
    setTimeout(() => setCopiedError(false), 2000);
  }, [activeError]);

  const handleShowLogs = useCallback(() => {
    if (vscodeApi) {
      vscodeApi.postMessage({ type: 'SHOW_LOGS' });
    }
  }, []);

  const handleReconnect = useCallback(() => {
    setActiveError(null);
    setConnectionStatus('reconnecting');
    logToExtension('INFO', 'User clicked Reconnect Now. Requesting active server port from extension host...');
    webviewTransport.reconnectNow();
  }, []);

  return (
    <CommandProvider manager={commandManager}>
      <div id="app">
        {viewMode !== 'grid' && viewMode !== 'semantic' && viewMode !== 'matrix' && viewMode !== 'project' && viewMode !== 'project-dependencies' && viewMode !== 'cicd' && viewMode !== 'infrastructure' && viewMode !== 'settings' && viewMode !== 'gate-editor' && viewMode !== 'icon-legend' && viewMode !== 'domain-identifier' && (
          <Toolbar
            viewMode={viewMode}
            onSwitchViewMode={(m) => handleViewModeChange(m)}
            allProjects={allProjects}
            projectPaths={projectPaths}
            selectedProject={selectedProject}
            onSelectProject={(p) => handleSelectProject(p, 'flow')}
            connectionStatus={connectionStatus}
            onFitView={() => {
              if (viewMode === 'flow') {
                flowFitViewRef.current?.();
              } else if (viewMode === 'contexts') {
                requestContexts();
              } else {
                requestArchitecture();
              }
            }}
            onRefresh={() => {
              if ((viewMode as string) === 'semantic' || (viewMode as string) === 'matrix') {
                requestDomain();
              } else if (viewMode === 'contexts') {
                setContextsGraph(null);
                requestContexts();
              } else if (viewMode === 'layers') {
                setLayersGraph(null);
                requestLayers();
              } else if (viewMode === 'flow') {
                requestDependencies(selectedProject);
              } else {
                requestArchitecture();
              }
            }}
            cypherQuery={cypherQuery}
            onCypherQueryChange={setCypherQuery}
            onRunCypher={handleRunCypher}
            showTests={showTests}
            onToggleShowTests={handleToggleShowTests}
            canGoBack={commandSnapshot.canUndo}
            canGoForward={commandSnapshot.canRedo}
            onGoBack={() => commandManager.undo()}
            onGoForward={() => commandManager.redo()}
            undoDescription={commandSnapshot.undoDescription}
            redoDescription={commandSnapshot.redoDescription}
            groupLayers={groupLayers}
            onToggleGroupLayers={handleToggleGroupLayers}
            isScanning={isScanning}
            scanProgress={scanProgress}
            onTriggerScan={handleTriggerScan}
            graphStats={graphStats}
            onTriggerIntent={() => {
              if (vscodeApi) {
                vscodeApi.postMessage({ type: 'TRIGGER_INTENT' });
              }
            }}
            onManageModel={() => {
              handleViewModeChange('settings');
            }}
          />
        )}

        {scanNotification && (
          <div className={`scan-toast ${scanNotification.type}`}>
            <span className="toast-icon" style={{ display: 'inline-flex', alignItems: 'center' }}>
              {scanNotification.type === 'success' ? (
                <CheckCircleIcon size={14} />
              ) : scanNotification.type === 'info' ? (
                <InfoIcon size={14} />
              ) : (
                <XCircleIcon size={14} />
              )}
            </span>
            <span className="toast-text">{scanNotification.text}</span>
          </div>
        )}

        {!activeError && connectionStatus === 'reconnecting' && viewMode !== 'icon-legend' && (
          <div className="scan-toast info" role="status" aria-live="polite">
            <span className="toast-icon" style={{ display: 'inline-flex', alignItems: 'center' }}><RefreshCwIcon size={14} /></span>
            <span className="toast-text">Reconnecting to CodeExplorer backend…</span>
          </div>
        )}

        {activeError && (
          <div className="error-banner" role="alert">
            <div className="error-banner-main">
              <div className="error-badge-icon"><AlertTriangleIcon size={18} /></div>
              <div className="error-content">
                <div className="error-header">
                  {activeError.code && <span className="error-code-badge">{activeError.code}</span>}
                  <span className="error-title">{activeError.message}</span>
                </div>
                {showErrorDetails && activeError.details && (
                  <pre className="error-details-view">{activeError.details}</pre>
                )}
              </div>
              <div className="error-actions">
                {activeError.details && (
                  <button className="error-action-btn secondary" onClick={() => setShowErrorDetails((prev) => !prev)}>
                    {showErrorDetails ? 'Hide Details' : 'View Details'}
                  </button>
                )}
                <button className="error-action-btn secondary" onClick={handleCopyError} title="Copy error details to clipboard">
                  {copiedError ? '✓ Copied' : 'Copy'}
                </button>
                <button className="error-action-btn secondary" onClick={handleShowLogs} title="Open VS Code Output Channel">
                  Show Logs
                </button>
                {activeError.code === 'SCHEMA_OUTDATED' && (
                  <>
                    <button className="error-action-btn primary" onClick={handleUpgradeSchema} title="Convert database schema in-place">
                      Convert Schema
                    </button>
                    <button className="error-action-btn secondary" onClick={() => { setActiveError(null); handleTriggerScan(true); }} title="Clear database and rebuild graph from source">
                      Rebuild Graph
                    </button>
                  </>
                )}
                {(connectionStatus === 'disconnected' || connectionStatus === 'error' || connectionStatus === 'reconnecting') && (
                  <button className="error-action-btn primary" onClick={handleReconnect} title="Reconnect to server">
                    {connectionStatus === 'reconnecting' ? 'Reconnecting now...' : 'Reconnect Now'}
                  </button>
                )}
                <button className="error-action-btn close" onClick={() => setActiveError(null)} title="Dismiss error">
                  ✕
                </button>
              </div>
            </div>
          </div>
        )}

        <main className="main-viewport">
        {(() => {
          const needsInitialGraph = computeNeedsInitialGraph({
            viewMode,
            hasFullGraph: Boolean(fullGraph),
            hasFlowGraph: Boolean(flowGraph),
            hasContextsGraph: Boolean(contextsGraph),
            hasLayersGraph: Boolean(layersGraph),
            hasDomainGraph: Boolean(domainGraph),
            hasC1Graph: Boolean(c1Graph),
            connectionStatus,
            activeErrorCode: activeError?.code,
          });

          const isMigratingStage = Boolean(
            scanProgress?.isMigrating || scanProgress?.stage === 'migration'
          );

          // Progress details live exclusively in VS Code native Notification / Status Bar.
          // When a diagram has not loaded yet, show only a minimal neutral spinner so the canvas
          // never appears blank without duplicating percentages, progress bars, or filenames.
          if (!needsInitialGraph) {
            return null;
          }

          return (
            <div className="view-loading-overlay">
              <div className="view-loading-card">
                <div className="view-loading-spinner" />
                <div className="view-loading-content">
                  <span className="view-loading-title">
                    {isScanning
                      ? isMigratingStage
                        ? 'Waiting for database migration...'
                        : 'Waiting for workspace index...'
                      : viewMode === 'flow'
                        ? `Loading dependencies for ${selectedProject || 'project'}...`
                        : viewMode === 'contexts'
                          ? 'Loading Bounded Context Map...'
                          : viewMode === 'layers'
                            ? 'Loading Architecture Tiers...'
                            : viewMode === 'semantic'
                              ? 'Loading Domain Architecture...'
                              : viewMode === 'matrix'
                                ? 'Loading Architecture Matrix...'
                                : viewMode === 'c1'
                                  ? 'Loading System Context...'
                                  : 'Loading architecture graph...'}
                  </span>
                  <span className="view-loading-subtitle">
                    {isScanning
                      ? 'This view will load automatically once ready'
                      : 'Querying CodeExplorer server'}
                  </span>
                </div>
              </div>
            </div>
          );
        })()}

          <ErrorBoundary onLogError={(err) => logToExtension('ERROR', `View crash: ${err.message}\n${err.stack}`)}>
            {viewMode === 'c1' && (
              <C1SystemContextView
                graph={c1Graph || fullGraph}
                allProjects={allProjects}
                onOpenFile={handleOpenFile}
                onDrillDownToC2={handleDrillDownToFlow}
                onSelectNode={handleSelectDrawerNode}
                selectedNodeId={selectedDrawerNode?.id}
                onForceLoad={() => requestC1({ force: true })}
                onOpenNodeGrid={handleOpenNodeGrid}
              />
            )}

            {(viewMode === 'semantic' || viewMode === 'matrix') && singleCodeProject && (
              <div className="pm-single-project-banner">
                <span>
                  This workspace has a single project (<strong>{singleCodeProject}</strong>). Project Map shows its internal modules,
                  dependencies and cycles.
                </span>
                <button className="pm-icon-btn" onClick={() => handleOpenProjectMap(singleCodeProject)}>
                  Open Project Map
                </button>
              </div>
            )}

            {(viewMode === 'semantic' || viewMode === 'matrix') && (
              <DomainArchitectureView
                mode={viewMode === 'matrix' ? 'matrix' : 'map'}
                graph={domainGraph}
                serverHttpUrl={serverHttpUrl}
                onOpenFile={handleOpenFile}
                onFocusInFlow={handleDrillDownToFlow}
                onOpenProjectMap={handleOpenProjectMap}
                onSwitchToContexts={() => handleViewModeChange('contexts')}
                onSetDomainOverride={handleSetDomainOverride}
                availableDomains={availableDomains}
                isClustered={domainGraph?.metadata?.isClustered === 'true' || domainGraph?.metadata?.clustered === 'true'}
                clusterMode={(domainGraph?.metadata?.clusterMode as 'off' | 'role' | 'domain' | undefined) ?? undefined}
                expandedClusters={expandedClusters}
                onToggleClusterMode={handleToggleClusterMode}
                onSetClusterMode={handleSetClusterMode}
                onExpandCluster={handleExpandCluster}
                onCollapseCluster={handleCollapseCluster}
                onCollapseAllClusters={handleCollapseAllClusters}
                onRefresh={() => {
                  requestDomain();
                }}
                onForceLoad={() => requestDomain({ force: true })}
                onTypeFiltersChange={(filters) => {
                  domainTypeFiltersRef.current = filters;
                  requestDomain({ hiddenTypes: filters.hiddenTypes, groupedTypes: filters.groupedTypes });
                }}
                onOpenNodeGrid={handleOpenNodeGrid}
              />
            )}

            {viewMode === 'project' && (
              <ProjectMapView
                serverHttpUrl={serverHttpUrl}
                project={projectMapProject}
                onProjectChange={handleProjectMapProjectChange}
                onOpenFile={handleOpenFile}
                onOpenNodeGrid={handleOpenNodeGrid}
              />
            )}

            {viewMode === 'project-dependencies' && (
              <ProjectDependenciesView
                serverHttpUrl={serverHttpUrl}
                scope={projectMapProject}
                onScopeChange={handleProjectMapProjectChange}
                onOpenProjectMap={handleOpenProjectMap}
                onOpenFile={handleOpenFile}
                onOpenNodeGrid={handleOpenNodeGrid}
              />
            )}

            {viewMode === 'cicd' && (
              <CicdPipelineView
                serverHttpUrl={serverHttpUrl}
                onOpenFile={handleOpenFile}
                onSelectNode={handleSelectDrawerNode}
                onOpenNodeGrid={handleOpenNodeGrid}
              />
            )}

            {viewMode === 'infrastructure' && (
              <DeploymentMapView
                serverHttpUrl={serverHttpUrl}
                onOpenFile={handleOpenFile}
                onOpenNodeGrid={handleOpenNodeGrid}
              />
            )}

            {viewMode === 'contexts' && (
              <BoundedContextMapView
                graph={contextsGraph}
                focusTarget={focusTargetContext}
                onOpenFile={handleOpenFile}
                onTriggerScan={handleTriggerScan}
                onRefresh={() => {
                  setContextsGraph(null);
                  requestContexts();
                }}
                onForceLoad={() => requestContexts({ force: true })}
                onOpenNodeGrid={handleOpenNodeGrid}
                onTriggerIntent={() => {
                  if (vscodeApi) {
                    vscodeApi.postMessage({ type: 'TRIGGER_INTENT' });
                  }
                }}
                onManageModel={() => {
                  handleViewModeChange('settings');
                }}
              />
            )}

            {viewMode === 'layers' && (
              <LayeredArchitectureView
                graph={layersGraph || fullGraph}
                onOpenFile={handleOpenFile}
                onFocusInFlow={handleDrillDownToFlow}
                showTests={showTests}
                collapsedLayers={collapsedLayers}
                onToggleLayer={handleToggleLayerCollapse}
                onSelectNode={handleSelectDrawerNode}
                selectedNodeId={selectedDrawerNode?.id}
              />
            )}

            {viewMode === 'flow' && (
              <ProjectFlowView
                graph={flowGraph}
                fullGraph={fullGraph}
                onSelectProject={(p) => handleSelectProject(p, 'flow')}
                onOpenFile={handleOpenFile}
                expandedCategories={flowExpandedCategories}
                onToggleCategory={handleToggleFlowCategory}
                expandedCards={flowExpandedCards}
                onToggleCardExpand={handleToggleFlowCardExpand}
                visibleEdgeTypes={flowVisibleEdgeTypes}
                onToggleEdgeType={handleToggleFlowEdgeType}
                onResetLevels={handleResetFlowLevels}
                onSelectNode={handleSelectDrawerNode}
                selectedNodeId={selectedDrawerNode?.id}
                onRegisterFitView={(fn) => {
                  flowFitViewRef.current = fn;
                }}
              />
            )}

            {viewMode === 'full' && (
              <CytoscapeView
                graph={fullGraph}
                onOpenFile={handleOpenFile}
                onSelectNode={handleSelectDrawerNode}
                groupLayers={groupLayers}
                onToggleGroupLayers={handleToggleGroupLayers}
                showTests={showTests}
                collapsedLayers={collapsedLayers}
                onToggleLayerCollapse={handleToggleLayerCollapse}
                onForceLoad={() => requestArchitecture({ force: true })}
                onOpenNodeGrid={handleOpenNodeGrid}
              />
            )}

            {viewMode === 'grid' && (
              <NodeGridView
                category={gridCategory}
                graph={fullGraph}
                serverHttpUrl={serverHttpUrl}
                onOpenFile={handleOpenFile}
                onFocusInDiagram={(nodeId, kind) => {
                  const p = allProjects.find((name) => nodeId.toLowerCase().includes(name.toLowerCase()));
                  if (p) {
                    handleDrillDownToFlow(p);
                  } else {
                    if (vscodeApi) {
                      vscodeApi.postMessage({ type: 'OPEN_VIEW', viewMode: 'c1' });
                    } else {
                      handleViewModeChange('c1');
                    }
                  }
                }}
                onSelectNode={handleSelectDrawerNode}
                onSwitchView={(m) => {
                  if (vscodeApi) {
                    vscodeApi.postMessage({ type: 'OPEN_VIEW', viewMode: m });
                  } else {
                    handleViewModeChange(m);
                  }
                }}
              />
            )}

            {viewMode === 'mermaid' && (
              <MermaidDiagramView
                graph={fullGraph}
                serverHttpUrl={serverHttpUrl}
                onOpenFile={handleOpenFile}
                onOpenNodeGrid={handleOpenNodeGrid}
                onFocusNode={(nodeId, kind) => {
                  const p = allProjects.find((name) => nodeId.toLowerCase().includes(name.toLowerCase()));
                  if (p) {
                    handleDrillDownToFlow(p);
                  } else {
                    if (vscodeApi) {
                      vscodeApi.postMessage({ type: 'OPEN_VIEW', viewMode: 'c1' });
                    } else {
                      handleViewModeChange('c1');
                    }
                  }
                }}
              />
            )}

            {viewMode === 'settings' && (
              <SettingsView
                initialSettings={aiSettings || undefined}
                initialExtensionSettings={extensionSettings || undefined}
                availableBuiltinModels={builtinModels}
                availableExternalModels={externalModels}
                backends={aiBackends}
                onSaveSettings={handleSaveAiSettings}
                onSaveExtensionSettings={handleSaveExtensionSettings}
                onTestConnection={handleTestAiConnection}
                onFetchOpenAiModels={handleFetchOpenAiModels}
                onRefreshBackends={handleRefreshAiBackends}
                onClose={() => handleViewModeChange(settingsReturnViewRef.current || 'contexts')}
                testResult={testAiResult}
                isTesting={isTestingAi}
                isFetchingModels={isFetchingModels}
                fetchModelsError={fetchModelsError}
              />
            )}

            {viewMode === 'gate-editor' && (
              <GateEditorView gateId={gateEditorRequest?.gateId} serverHttpUrl={serverHttpUrl} onOpenFile={handleOpenFile} />
            )}

            {viewMode === 'ontology' && (
              <OntologyExplorerView serverHttpUrl={serverHttpUrl} onOpenNodeGrid={(kind, layerTitle) => { setGridCategory({ kind, layerTitle }); handleViewModeChange(VIEW_MODE_GRID); }} onRunSampleCypher={setCypherQuery} />
            )}

            {viewMode === 'icon-legend' && (
              <IconLegendView onOpenOntologyMap={() => handleViewModeChange('ontology')} />
            )}

            {viewMode === 'domain-identifier' && (
              <DomainIdentifierView
                onOpenSettings={() => {
                  vscodeApi?.postMessage({ type: 'GET_AI_SETTINGS' });
                  handleViewModeChange('settings');
                }}
                onOpenArchitectureMap={() => handleViewModeChange('semantic')}
              />
            )}
          </ErrorBoundary>
        </main>

        {/* Slide-out drawer for node inspection across all views (suppressed in semantic domain view, settings, gate editor, ontology map, and project-dependencies) */}
        {selectedDrawerNode && viewMode !== 'semantic' && viewMode !== 'project-dependencies' && viewMode !== 'cicd' && viewMode !== 'infrastructure' && viewMode !== 'settings' && viewMode !== 'gate-editor' && viewMode !== 'ontology' && viewMode !== 'icon-legend' && viewMode !== 'domain-identifier' && (
          <aside className="drawer" role="complementary" aria-label="Node Inspector">
            <div className="drawer-header">
              <span className={`badge badge-${(selectedDrawerNode.kind || '').toLowerCase()}`}>
                {selectedDrawerNode.kind}
              </span>
              <h3 title={selectedDrawerNode.displayName || selectedDrawerNode.name}>
                {selectedDrawerNode.displayName || selectedDrawerNode.name}
              </h3>
              <button
                className="close-btn"
                onClick={() => handleSelectDrawerNode(null)}
                title="Close Inspector (Esc)"
              >
                &times;
              </button>
            </div>
            <div className="drawer-content">
              {/* Quick Actions */}
              <div className="drawer-actions-row">
                {(isProjectKind(selectedDrawerNode.kind) || ['database', 'topic'].includes(selectedDrawerNode.kind?.toLowerCase() || '')) && (
                  <button
                    className="drawer-action-btn primary"
                    onClick={() => handleDrillDownToFlow(selectedDrawerNode.name)}
                    title={`Inspect ${selectedDrawerNode.name} in Project Flow`}
                    style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}
                  >
                    <GitBranchIcon size={12} />
                    <span>Inspect in Flow</span>
                  </button>
                )}
                {selectedDrawerNode.filePath && !['database', 'topic'].includes(selectedDrawerNode.kind?.toLowerCase() || '') && (
                  <button
                    className="drawer-action-btn"
                    onClick={() => handleOpenFile(selectedDrawerNode.filePath!, selectedDrawerNode.lineStart)}
                    title="Open in VS Code Editor"
                    style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}
                  >
                    <FileTextIcon size={12} />
                    <span>Open Code</span>
                  </button>
                )}
              </div>

              {/* For Database and Topic: show all places where it is used instead of single Location */}
              {['database', 'topic'].includes(selectedDrawerNode.kind?.toLowerCase() || '') ? (
                <div className="drawer-field drawer-field-usages">
                  <label>
                    Used In ({drawerUsages ? drawerUsages.length : (drawerUsagesLoading ? '...' : 0)})
                  </label>
                  {drawerUsages && drawerUsages.length > 5 && (
                    <input
                      type="text"
                      className="drawer-group-search-input"
                      placeholder={`Filter ${drawerUsages.length} usages...`}
                      value={drawerUsagesFilter}
                      onChange={(e) => setDrawerUsagesFilter(e.target.value)}
                    />
                  )}
                  {drawerUsagesLoading && !drawerUsages && (
                    <div className="drawer-usages-loading">Loading usages...</div>
                  )}
                  {drawerUsages && drawerUsages.length === 0 && (
                    <div className="drawer-usages-empty">No direct usages indexed in workspace</div>
                  )}
                  {filteredDrawerUsages && filteredDrawerUsages.length === 0 && drawerUsages && drawerUsages.length > 0 && (
                    <div className="drawer-usages-empty">No matching usages found</div>
                  )}
                  {filteredDrawerUsages && filteredDrawerUsages.length > 0 && (
                    <div className="drawer-usages-list">
                      {filteredDrawerUsages.map((usage, idx) => (
                        <div key={idx} className="drawer-usage-item">
                          <div className="usage-item-header">
                            <span className={`badge badge-${(usage.sourceKind || '').toLowerCase()}`}>
                              {usage.sourceKind || 'Symbol'}
                            </span>
                            <span className="usage-source-name" title={usage.sourceId}>
                              {usage.sourceName}
                            </span>
                            <span className="usage-rel-badge">
                              {usage.relationship}
                            </span>
                          </div>
                          {usage.filePath && (
                            <div
                              className="clickable-code-link usage-link"
                              onClick={() => handleOpenFile(usage.filePath!, usage.lineStart)}
                              title={`Jump to ${usage.filePath}:${usage.lineStart || 1}`}
                              style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}
                            >
                              <FileTextIcon size={11} />
                              <span>{usage.filePath}{usage.lineStart ? `:${usage.lineStart}` : ''}</span>
                            </div>
                          )}
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              ) : (
                selectedDrawerNode.filePath && (
                  <div className="drawer-field">
                    <label>Location</label>
                    <div
                      className="clickable-code-link"
                      onClick={() => handleOpenFile(selectedDrawerNode.filePath!, selectedDrawerNode.lineStart)}
                      title="Click to jump to file"
                    >
                      {selectedDrawerNode.filePath}{selectedDrawerNode.lineStart ? `:${selectedDrawerNode.lineStart}` : ''}
                    </div>
                  </div>
                )
              )}

              {/* Special handling for ExternalReferences packages list */}
              {selectedDrawerNode.kind === 'ExternalReferences' && selectedDrawerNode.properties?.packages && (
                <div className="drawer-field">
                  <label>External Packages ({selectedDrawerNode.properties?.package_count || ''})</label>
                  <div className="drawer-packages-list">
                    {(() => {
                      try {
                        const pkgs = JSON.parse(selectedDrawerNode.properties.packages) as Array<{ name: string; version?: string; type?: string }>;
                        return pkgs.map((pkg, idx) => (
                          <div key={idx} className="drawer-package-item">
                            <span className="pkg-name">{pkg.name}</span>
                            {pkg.version && <span className="pkg-version">{pkg.version}</span>}
                          </div>
                        ));
                      } catch {
                        return <div>{selectedDrawerNode.properties.packages}</div>;
                      }
                    })()}
                  </div>
                </div>
              )}

              {/* Special handling for Group items list */}
              {selectedDrawerNode.kind === 'Group' && selectedDrawerNode.properties?.items && (
                <div className="drawer-field">
                  <label>Group Members ({selectedDrawerNode.properties?.total_count || ''})</label>
                  <GroupDrawerItems
                    itemsJson={selectedDrawerNode.properties.items}
                    onOpenFile={handleOpenFile}
                    onDrillDown={handleDrillDownToFlow}
                  />
                </div>
              )}

              {/* Architectural Tier badge if available */}
              {(() => {
                const props = selectedDrawerNode.properties || {};
                const tierName = props.layerName || (props.layerId ? props.layerId.replace('layer_', '').replace(/_/g, ' ') : null);
                if (!tierName) return null;
                const tierColor = props.layerColor || '#6366f1';
                const tierIcon = props.layerIcon;
                const tierOrder = props.layerOrder;
                return (
                  <div className="drawer-field">
                    <label>Architectural Tier</label>
                    <div className="drawer-tier-badge" style={{ borderColor: tierColor, background: `${tierColor}18` }}>
                      <span className="drawer-tier-icon" style={{ display: 'inline-flex', alignItems: 'center' }}>
                        {tierIcon ? tierIcon : <LandmarkIcon size={12} />}
                      </span>
                      <span className="drawer-tier-name" style={{ color: tierColor }}>{tierName}</span>
                      {tierOrder !== undefined && tierOrder !== '' && (
                        <span className="drawer-tier-order">(Tier {tierOrder})</span>
                      )}
                    </div>
                  </div>
                );
              })()}

              {/* Properties list */}
              {selectedDrawerNode.properties && (() => {
                const hiddenKeys = new Set([
                  'packages',
                  'items',
                  'column',
                  'flow_direction',
                  'is_semantic_entity',
                  'layer',
                  'layerId',
                  'layerName',
                  'layerOrder',
                  'layerColor',
                  'layerIcon',
                  'name',
                  'path',
                  'filePath',
                  'file_path',
                ]);
                const visibleEntries = Object.entries(selectedDrawerNode.properties)
                  .filter(([k]) => !hiddenKeys.has(k));
                if (visibleEntries.length === 0) return null;
                return (
                  <div className="drawer-field">
                    <label>Properties</label>
                    <div className="property-list">
                      {visibleEntries.map(([k, v]) => (
                        <div key={k} className="prop-item">
                          <span className="prop-key">{k}</span>
                          <span className="prop-val" title={String(v)}>{String(v)}</span>
                        </div>
                      ))}
                    </div>
                  </div>
                );
              })()}
            </div>
          </aside>
        )}
      </div>
    </CommandProvider>
  );
};

function GroupDrawerItems({
  itemsJson,
  onOpenFile,
  onDrillDown,
}: {
  itemsJson: string;
  onOpenFile: (file: string, line?: number) => void;
  onDrillDown: (projectName: string) => void;
}) {
  const [query, setQuery] = useState('');
  const items = useMemo(() => {
    try {
      return JSON.parse(itemsJson) as Array<{
        id: string;
        name: string;
        filePath?: string;
        lineStart?: number;
        properties?: Record<string, string>;
      }>;
    } catch {
      return [];
    }
  }, [itemsJson]);

  const filtered = useMemo(() => {
    if (!query) return items;
    const q = query.toLowerCase();
    return items.filter(
      (it) => it.name.toLowerCase().includes(q) || (it.filePath || '').toLowerCase().includes(q)
    );
  }, [items, query]);

  return (
    <div className="drawer-group-items-wrap">
      {items.length > 8 && (
        <input
          type="text"
          className="drawer-group-search-input"
          placeholder={`Filter ${items.length} items...`}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
      )}
      <div className="drawer-packages-list" style={{ maxHeight: '350px', overflowY: 'auto' }}>
        {filtered.map((item, idx) => {
          const rawMethod =
            item.properties?.method ||
            (item.name.startsWith('GET:')
              ? 'GET'
              : item.name.startsWith('POST:')
              ? 'POST'
              : item.name.startsWith('DELETE:')
              ? 'DELETE'
              : undefined);
          const cleanName = item.name.replace(/^[A-Z]+:/, '');

          return (
            <div
              key={idx}
              className="drawer-package-item"
              style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: '8px' }}
            >
              <div style={{ minWidth: 0, flex: 1, overflow: 'hidden', textOverflow: 'ellipsis' }}>
                {rawMethod && (
                  <span
                    className={`c1-method-badge c1-method-${rawMethod.toLowerCase()}`}
                    style={{ marginRight: '6px' }}
                  >
                    {rawMethod}
                  </span>
                )}
                <span className="pkg-name" title={item.name} style={{ fontSize: '11px' }}>
                  {cleanName}
                </span>
              </div>
              <div style={{ display: 'flex', gap: '4px', flexShrink: 0 }}>
                {item.filePath && (
                  <button
                    className="drawer-action-btn"
                    style={{ padding: '2px 5px', fontSize: '10px' }}
                    onClick={() => onOpenFile(item.filePath!, item.lineStart)}
                    title="Open in Editor"
                  >
                    <FileTextIcon size={11} />
                  </button>
                )}
                {isProjectKind(item.properties?.role || '') && (
                  <button
                    className="drawer-action-btn primary"
                    style={{ padding: '2px 5px', fontSize: '10px' }}
                    onClick={() => onDrillDown(cleanName)}
                    title="Inspect in Flow"
                  >
                    <GitBranchIcon size={11} />
                  </button>
                )}
              </div>
            </div>
          );
        })}
        {filtered.length === 0 && (
          <div style={{ padding: '8px', color: '#94a3b8', fontSize: '11px' }}>No matching items</div>
        )}
      </div>
    </div>
  );
}
