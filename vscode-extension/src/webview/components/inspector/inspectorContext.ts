import type {
  OntologyNodeSchemaDto,
  OntologySchemaDocumentDto,
} from '../../../../../proto/types';
import type { OrbitConfig } from '../../layout/orbitConfig';
import type {
  DomainLayoutName,
  EdgeCurveMode,
  OrbitLegendItem,
  SelectedNodeDetail,
  SelectedEdgeDetail,
  EntityKind,
} from '../DomainArchitectureView';
import type { CustomNodeGroup, NodeContentMode, NodeSizingMode, NodeLabelMode } from '../../domain/types';
import type { RawEdgeInfo } from '../../domain/components/DomainInspector';
import type { EdgeCategory } from '../flowEdgeRenderer';

export type InspectorContextKind = 'architecture' | 'flow' | 'ontology';

export interface InspectorOverviewMetric {
  label: string;
  value: string | number;
  color?: string;
}

export interface InspectorOverviewState {
  title: string;
  subtitle?: string;
  icon?: string;
  metrics: InspectorOverviewMetric[];
  actionBanner?: {
    text: string;
    actionLabel: string;
    isActive: boolean;
    presetId?: string;
  };
}

export interface InspectorVisibilityPresetState {
  id: string;
  label: string;
  description?: string;
  icon?: string;
  isActive: boolean;
  badge?: string | number;
}

/**
 * Architecture / Project Map / Project Dependencies synced inspector state.
 * `contextKind` is optional for backward compatibility with existing producers
 * and defaults to `'architecture'`.
 */
export interface InspectorSyncedState {
  contextKind?: 'architecture';
  hudLabel?: string;
  hudTitle?: string;
  isMatrixMode: boolean;
  effectiveSidebarTab: 'info' | 'orbits' | 'visibility' | 'settings';
  hasOrbitLegend: boolean;
  orbitLegendItems: OrbitLegendItem[];
  hiddenCount: number;
  // Info tab
  selectedNode: SelectedNodeDetail | null;
  selectedEdge: SelectedEdgeDetail | null;
  nodeDetailEntries: Array<[string, SelectedNodeDetail]>;
  rawEdges: RawEdgeInfo[];
  isInspectorCollapsed: boolean;
  isEdgeInspectorCollapsed: boolean;
  isFocusActive?: boolean;
  availableDomains: string[];
  // Settings & Geometry
  layoutName: DomainLayoutName;
  spacingFactor: number;
  airFactor?: number;
  orbitGapFactor?: number;
  orbitDistance: number;
  minOrbitNodeDistance: number;
  autoSizing?: boolean;
  autoRelayoutOnFilter: boolean;
  orbitConfig: OrbitConfig;
  hiddenOrbitTiers: number[];
  echelonEntries: Array<[string, number]>;
  hiddenNodeIds: string[];
  hiddenTypes: EntityKind[];
  hideSingleConnectionDbs: boolean;
  muteFoundationLibEdges?: boolean;
  hidePrivateLibs?: boolean;
  hideFoundationLibs?: boolean;
  hideIsolatedNodes: boolean;
  showTransitiveEdges: boolean;
  counts: {
    ingress?: number;
    services?: number;
    workers?: number;
    cli?: number;
    testSuites?: number;
    libraries?: number;
    foundationLibs?: number;
    foundationLibThreshold?: number;
    privateLibs?: number;
    sharedLibs?: number;
    databases?: number;
    singleConnDbs?: number;
    sharedDbs?: number;
    topics?: number;
    external?: number;
    serviceCalls?: number;
    messages?: number;
    transitiveCalls?: number;
  };
  groupedTypes: EntityKind[];
  customGroups: CustomNodeGroup[];
  nodeContentMode: NodeContentMode;
  nodeSizingMode: NodeSizingMode;
  edgeCurveMode: EdgeCurveMode;
  edgeLabelsOnHover: boolean;
  baseIconSize: number;
  fontSize: number;
  labelScale?: number;
  nodeLabelMode?: NodeLabelMode;
  curveFactor: number;
  wheelSensitivity: number;
  defaultOrbitConfig?: OrbitConfig;
  inspectorOverview?: InspectorOverviewState;
  customVisibilityPresets?: InspectorVisibilityPresetState[];
}

export interface FlowInspectorNodeSummary {
  id: string;
  name: string;
  kind: string;
  badgeLabel: string;
  badgeColor: string;
  secondaryBadge?: string;
  filePath?: string;
  lineStart?: number;
  properties: Array<{ key: string; value: string }>;
}

export interface FlowInspectorConnectionRef {
  id: string;
  name: string;
  badgeLabel: string;
  badgeColor: string;
  relationLabel: string;
}

export interface FlowInspectorGroupItem {
  id: string;
  label: string;
  sublabel?: string;
  badge?: string;
  active: boolean;
}

export interface FlowInspectorFilterItem {
  id: EdgeCategory;
  label: string;
  color: string;
  active: boolean;
}

/**
 * Generalized Flow DAG synced inspector state (CI/CD Pipelines, Infrastructure Map, Data Lineage).
 */
export interface FlowInspectorSyncedState {
  contextKind: 'flow';
  hudLabel: string;
  hudTitle: string;
  groupsLabel: string;
  overview: InspectorOverviewState;
  selectedNode: FlowInspectorNodeSummary | null;
  upstream: FlowInspectorConnectionRef[];
  downstream: FlowInspectorConnectionRef[];
  groups: FlowInspectorGroupItem[];
  filters: FlowInspectorFilterItem[];
  allowTransitiveReduction: boolean;
  hideTransitive: boolean;
  allCardsExpanded: boolean;
}

export type FlowInspectorAction =
  | { type: 'FLOW_SELECT_NODE'; nodeId: string | null }
  | { type: 'FLOW_SELECT_GROUP'; groupId: string }
  | { type: 'FLOW_TOGGLE_EDGE_TYPE'; category: EdgeCategory }
  | { type: 'FLOW_TOGGLE_TRANSITIVE' }
  | { type: 'FLOW_SET_ALL_EXPANDED'; expanded: boolean }
  | { type: 'FLOW_OPEN_FILE'; filePath: string; lineStart?: number }
  | { type: 'FLOW_FIT_VIEW' }
  | { type: 'FLOW_REFRESH' };

/**
 * Ontology Explorer synced inspector state.
 */
export interface OntologyInspectorSyncedState {
  contextKind: 'ontology';
  hudTitle: string;
  selectedKind: string;
  selectedNode: OntologyNodeSchemaDto | null;
  selectedLayerTitle?: string;
  selectedWorkspaceCount: number;
  workspaceHasNodes: boolean;
  activeWorkspaceKindsCount: number;
  searchQuery: string;
  showCommonProps: boolean;
  schema: OntologySchemaDocumentDto;
  activeCategories: string[];
  activeLayers: number[];
  onlyActiveInWorkspace: boolean;
  displayMode: 'graph' | 'layers';
}

export type OntologyInspectorAction =
  | { type: 'ONTOLOGY_SELECT_KIND'; kind: string }
  | { type: 'ONTOLOGY_TOGGLE_COMMON_PROPS' }
  | { type: 'ONTOLOGY_OPEN_NODE_GRID'; kind: string; layerTitle: string }
  | { type: 'ONTOLOGY_RUN_SAMPLE_CYPHER'; query: string }
  | { type: 'ONTOLOGY_TOGGLE_CATEGORY'; category: string }
  | { type: 'ONTOLOGY_TOGGLE_LAYER'; layerId: number }
  | { type: 'ONTOLOGY_TOGGLE_ACTIVE_ONLY' }
  | { type: 'ONTOLOGY_SET_DISPLAY_MODE'; mode: 'graph' | 'layers' };

export type InspectorContextEnvelope =
  | InspectorSyncedState
  | FlowInspectorSyncedState
  | OntologyInspectorSyncedState;

export function resolveInspectorContextKind(state: InspectorContextEnvelope): InspectorContextKind {
  return state.contextKind ?? 'architecture';
}
