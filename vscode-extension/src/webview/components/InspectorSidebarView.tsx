import React, { useState, useEffect, useCallback } from 'react';
import type { OrbitConfig } from '../layout/orbitConfig';
import type {
  DomainLayoutName,
  EdgeCurveMode,
  SelectedNodeDetail,
  SelectedEdgeDetail,
  EntityKind,
} from './DomainArchitectureView';
import type {
  NodeContentMode,
  NodeSizingMode,
  NodeLabelMode,
  SmartGroupRule,
  CustomNodeGroupInput,
} from '../domain/types';
import { getVsCodeApi } from '../vscodeApi';
import {
  InspectorContextEnvelope,
  InspectorContextKind,
  InspectorSyncedState,
  FlowInspectorSyncedState,
  FlowInspectorAction,
  OntologyInspectorSyncedState,
  OntologyInspectorAction,
  resolveInspectorContextKind,
} from './inspector/inspectorContext';
import { InspectorEmptyState } from './inspector/InspectorShell';
import { ArchitectureInspectorContext } from './inspector/ArchitectureInspectorContext';
import { FlowInspectorContext } from './inspector/FlowInspectorContext';
import { OntologyInspectorContext } from './inspector/OntologyInspectorContext';

export type {
  InspectorOverviewMetric,
  InspectorOverviewState,
  InspectorVisibilityPresetState,
  InspectorSyncedState,
  FlowInspectorSyncedState,
  FlowInspectorAction,
  OntologyInspectorSyncedState,
  OntologyInspectorAction,
  InspectorContextEnvelope,
} from './inspector/inspectorContext';

export type InspectorAction =
  | { type: 'SET_SIDEBAR_TAB'; tab: 'info' | 'orbits' | 'visibility' | 'settings' }
  | { type: 'SET_INSPECTOR_COLLAPSED'; collapsed: boolean }
  | { type: 'SET_EDGE_INSPECTOR_COLLAPSED'; collapsed: boolean }
  | { type: 'SELECT_NODE'; node: SelectedNodeDetail | null }
  | { type: 'SELECT_NODE_BY_ID'; id: string }
  | { type: 'SELECT_EDGE'; edge: SelectedEdgeDetail | null }
  | { type: 'CLEAR_SELECTION' }
  | { type: 'CLEAR_GRAPH_HIGHLIGHT' }
  | { type: 'HIDE_NODE'; id: string }
  | { type: 'UNGROUP_NODE'; node: SelectedNodeDetail }
  | { type: 'FOCUS_NODE'; node: SelectedNodeDetail }
  | { type: 'EXPAND_FOCUS_NEIGHBORS'; node: SelectedNodeDetail }
  | { type: 'OPEN_CLUSTER'; node: SelectedNodeDetail }
  | { type: 'REMOVE_FROM_GROUP'; groupId: string; memberId: string }
  | { type: 'FOCUS_IN_FLOW'; projectName: string }
  | { type: 'OPEN_PROJECT_MAP'; projectName: string }
  | { type: 'OPEN_FILE'; filePath: string; lineStart?: number }
  | { type: 'SET_DOMAIN_OVERRIDE'; serviceName: string; domain: string; context?: string; reset?: boolean }
  | { type: 'SET_LAYOUT'; layoutName: DomainLayoutName }
  | { type: 'SET_SPACING'; spacingFactor: number }
  | { type: 'SET_DENSITY_PRESET'; air: number; orbitGap: number }
  | { type: 'SET_ORBIT_DISTANCE'; orbitDistance: number }
  | { type: 'SET_MIN_ORBIT_NODE_DISTANCE'; minOrbitNodeDistance: number }
  | { type: 'SET_AUTO_SIZING'; enabled: boolean }
  | { type: 'SET_AUTO_RELAYOUT'; enabled: boolean }
  | { type: 'FORCE_RELAYOUT' }
  | { type: 'APPLY_ORBIT_CONFIG'; next: OrbitConfig; clearHiddenFor?: number[]; resetHidden?: boolean }
  | { type: 'TOGGLE_ORBIT_VISIBILITY'; levelIndex: number }
  | { type: 'HIGHLIGHT_ORBIT_NODES'; nodeIds: string[] }
  | { type: 'CLEAR_ORBIT_HIGHLIGHT' }
  | { type: 'UNHIDE_NODE'; id: string }
  | { type: 'RESTORE_ALL_HIDDEN' }
  | { type: 'TOGGLE_TYPE_VISIBILITY'; kind: EntityKind }
  | { type: 'TOGGLE_SINGLE_CONN_DBS' }
  | { type: 'TOGGLE_MUTE_FOUNDATION_LIBS' }
  | { type: 'TOGGLE_PRIVATE_LIBS' }
  | { type: 'TOGGLE_FOUNDATION_LIBS' }
  | { type: 'TOGGLE_ISOLATED_NODES' }
  | { type: 'TOGGLE_TRANSITIVE_EDGES' }
  | { type: 'TOGGLE_TYPE_GROUPING'; kind: EntityKind }
  | { type: 'CREATE_CUSTOM_GROUP'; name: string; nodeIds: string[]; rule?: SmartGroupRule }
  | { type: 'CREATE_CUSTOM_GROUPS'; groups: CustomNodeGroupInput[] }
  | { type: 'TOGGLE_CUSTOM_GROUP_COLLAPSE'; groupId: string }
  | { type: 'DELETE_CUSTOM_GROUP'; groupId: string }
  | { type: 'DELETE_CUSTOM_GROUP_BATCH'; batchId: string }
  | { type: 'SET_NODE_CONTENT_MODE'; mode: NodeContentMode }
  | { type: 'SET_NODE_SIZING_MODE'; mode: NodeSizingMode }
  | { type: 'SET_EDGE_CURVE_MODE'; mode: EdgeCurveMode }
  | { type: 'SET_EDGE_LABELS_ON_HOVER'; onHover: boolean }
  | { type: 'SET_BASE_ICON_SIZE'; size: number }
  | { type: 'SET_FONT_SIZE'; fontSize: number }
  | { type: 'SET_LABEL_SCALE'; labelScale: number }
  | { type: 'SET_NODE_LABEL_MODE'; mode: NodeLabelMode }
  | { type: 'SET_CURVE_FACTOR'; curveFactor: number }
  | { type: 'SET_WHEEL_SENSITIVITY'; wheelSensitivity: number }
  | { type: 'TOGGLE_CUSTOM_PRESET'; presetId: string }
  | { type: 'TRIGGER_OVERVIEW_BANNER'; presetId?: string };

export type AnyInspectorAction = InspectorAction | FlowInspectorAction | OntologyInspectorAction;

function applyOptimisticArchitectureAction(
  prev: InspectorSyncedState,
  action: InspectorAction
): InspectorSyncedState {
  switch (action.type) {
    case 'SET_SIDEBAR_TAB':
      return { ...prev, effectiveSidebarTab: action.tab };
    case 'SET_LAYOUT':
      return { ...prev, layoutName: action.layoutName };
    case 'SET_SPACING':
      return { ...prev, spacingFactor: action.spacingFactor, airFactor: action.spacingFactor };
    case 'SET_DENSITY_PRESET':
      return { ...prev, airFactor: action.air, orbitGapFactor: action.orbitGap, autoSizing: true };
    case 'SET_ORBIT_DISTANCE':
      return { ...prev, orbitDistance: action.orbitDistance, autoSizing: false };
    case 'SET_MIN_ORBIT_NODE_DISTANCE':
      return { ...prev, minOrbitNodeDistance: action.minOrbitNodeDistance, autoSizing: false };
    case 'SET_AUTO_SIZING':
      return { ...prev, autoSizing: action.enabled };
    case 'SET_AUTO_RELAYOUT':
      return { ...prev, autoRelayoutOnFilter: action.enabled };
    case 'SET_NODE_CONTENT_MODE':
      return { ...prev, nodeContentMode: action.mode };
    case 'SET_NODE_SIZING_MODE':
      return { ...prev, nodeSizingMode: action.mode };
    case 'SET_EDGE_CURVE_MODE':
      return { ...prev, edgeCurveMode: action.mode };
    case 'SET_EDGE_LABELS_ON_HOVER':
      return { ...prev, edgeLabelsOnHover: action.onHover };
    case 'SET_FONT_SIZE':
      return { ...prev, fontSize: action.fontSize };
    case 'SET_LABEL_SCALE':
      return { ...prev, labelScale: action.labelScale };
    case 'SET_NODE_LABEL_MODE':
      return { ...prev, nodeLabelMode: action.mode };
    case 'SET_CURVE_FACTOR':
      return { ...prev, curveFactor: action.curveFactor };
    case 'SET_WHEEL_SENSITIVITY':
      return { ...prev, wheelSensitivity: action.wheelSensitivity };
    case 'TOGGLE_TYPE_GROUPING': {
      const current = new Set(prev.groupedTypes || []);
      if (current.has(action.kind)) current.delete(action.kind);
      else current.add(action.kind);
      return { ...prev, groupedTypes: Array.from(current) };
    }
    case 'TOGGLE_TYPE_VISIBILITY': {
      const current = new Set(prev.hiddenTypes || []);
      if (current.has(action.kind)) current.delete(action.kind);
      else current.add(action.kind);
      return { ...prev, hiddenTypes: Array.from(current) };
    }
    case 'TOGGLE_CUSTOM_GROUP_COLLAPSE':
      return {
        ...prev,
        customGroups: (prev.customGroups || []).map((g) =>
          g.id === action.groupId ? { ...g, collapsed: !g.collapsed } : g
        ),
      };
    case 'DELETE_CUSTOM_GROUP':
      return {
        ...prev,
        customGroups: (prev.customGroups || []).filter((g) => g.id !== action.groupId),
      };
    default:
      return prev;
  }
}

type InspectorContextRenderer = (
  state: InspectorContextEnvelope,
  dispatch: (action: AnyInspectorAction) => void
) => React.ReactElement;

/**
 * Open/Closed Contextual Inspector Registry.
 * Adding a new diagram inspector context only requires registering one renderer here.
 */
const INSPECTOR_CONTEXT_REGISTRY: Record<InspectorContextKind, InspectorContextRenderer> = {
  architecture: (state, dispatch) => (
    <ArchitectureInspectorContext
      state={state as InspectorSyncedState}
      dispatch={dispatch as (action: InspectorAction) => void}
    />
  ),
  flow: (state, dispatch) => (
    <FlowInspectorContext
      state={state as FlowInspectorSyncedState}
      dispatch={dispatch as (action: FlowInspectorAction) => void}
    />
  ),
  ontology: (state, dispatch) => (
    <OntologyInspectorContext
      state={state as OntologyInspectorSyncedState}
      dispatch={dispatch as (action: OntologyInspectorAction) => void}
    />
  ),
};

export const InspectorSidebarView: React.FC = () => {
  const [state, setState] = useState<InspectorContextEnvelope | null>(null);

  const dispatch = useCallback((action: AnyInspectorAction) => {
    setState((prev) => {
      if (!prev) return prev;
      if (resolveInspectorContextKind(prev) === 'architecture') {
        return applyOptimisticArchitectureAction(
          prev as InspectorSyncedState,
          action as InspectorAction
        );
      }
      return prev;
    });
    getVsCodeApi()?.postMessage({
      type: 'INSPECTOR_ACTION',
      action,
    });
  }, []);

  useEffect(() => {
    const handleMessage = (event: MessageEvent) => {
      const msg = event.data;
      if (msg?.type === 'INSPECTOR_STATE_SYNC' && msg.state) {
        setState(msg.state as InspectorContextEnvelope);
      }
    };
    window.addEventListener('message', handleMessage);
    getVsCodeApi()?.postMessage({ type: 'WEBVIEW_READY' });
    return () => window.removeEventListener('message', handleMessage);
  }, []);

  if (!state) {
    return <InspectorEmptyState />;
  }

  const kind = resolveInspectorContextKind(state);
  const renderer = INSPECTOR_CONTEXT_REGISTRY[kind];
  return renderer ? renderer(state, dispatch) : <InspectorEmptyState />;
};
