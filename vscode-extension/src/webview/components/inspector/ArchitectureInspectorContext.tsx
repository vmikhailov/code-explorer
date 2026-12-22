import React, { useMemo, useState } from 'react';
import { DEFAULT_ORBIT_CONFIG } from '../../layout/orbitConfig';
import { SelectedNodeDetail, EntityKind } from '../DomainArchitectureView';
import { DomainInspector } from '../../domain/components/DomainInspector';
import { DomainOrbitsPanel } from '../../domain/components/DomainOrbitsPanel';
import { DomainVisibilityPanel } from '../../domain/components/DomainVisibilityPanel';
import { DomainSettingsPanel } from '../../domain/components/DomainSettingsPanel';
import { DomainOverrideModal } from '../DomainOverrideModal';
import { InfoIcon, LayersIcon, EyeIcon, SettingsIcon, OutlineIcon } from '../Icons';
import { getVsCodeApi } from '../../vscodeApi';
import type { InspectorSyncedState } from './inspectorContext';
import type { InspectorAction } from '../InspectorSidebarView';
import {
  InspectorShell,
  InspectorStatStrip,
  InspectorOverviewCard,
  InspectorTabDef,
} from './InspectorShell';

export interface ArchitectureInspectorContextProps {
  state: InspectorSyncedState;
  dispatch: (action: InspectorAction) => void;
}

/**
 * Contextual Inspector renderer for `contextKind: 'architecture'`
 * (Architecture Map, Project Map, Project Dependencies).
 */
export const ArchitectureInspectorContext: React.FC<ArchitectureInspectorContextProps> = ({
  state,
  dispatch,
}) => {
  const [overrideModalOpen, setOverrideModalOpen] = useState(false);
  const [overrideTargetService, setOverrideTargetService] = useState('');

  const nodeDetailMap = useMemo(
    () => new Map<string, SelectedNodeDetail>(state.nodeDetailEntries || []),
    [state.nodeDetailEntries]
  );
  const echelonMap = useMemo(
    () => new Map<string, number>(state.echelonEntries || []),
    [state.echelonEntries]
  );
  const hiddenNodeIds = useMemo(
    () => new Set<string>(state.hiddenNodeIds || []),
    [state.hiddenNodeIds]
  );
  const hiddenTypes = useMemo(
    () => new Set<EntityKind>(state.hiddenTypes || []),
    [state.hiddenTypes]
  );
  const hiddenOrbitTiers = useMemo(
    () => new Set<number>(state.hiddenOrbitTiers || []),
    [state.hiddenOrbitTiers]
  );
  const groupedTypes = useMemo(
    () => new Set<EntityKind>(state.groupedTypes || []),
    [state.groupedTypes]
  );

  const orbitLegendItems = state.orbitLegendItems || [];
  const orbitConfig = state.orbitConfig || DEFAULT_ORBIT_CONFIG;

  const {
    effectiveSidebarTab,
    hasOrbitLegend,
    hiddenCount,
    selectedNode,
    selectedEdge,
    rawEdges,
    isInspectorCollapsed,
    isEdgeInspectorCollapsed,
    layoutName,
    spacingFactor,
    orbitDistance,
    minOrbitNodeDistance,
    autoRelayoutOnFilter,
    hideSingleConnectionDbs,
    muteFoundationLibEdges,
    hidePrivateLibs,
    hideFoundationLibs,
    hideIsolatedNodes,
    showTransitiveEdges,
    counts,
    customGroups,
    nodeContentMode,
    nodeSizingMode,
    edgeCurveMode,
    edgeLabelsOnHover,
    baseIconSize = 52,
    fontSize,
    curveFactor,
    wheelSensitivity,
    isMatrixMode,
    defaultOrbitConfig,
    inspectorOverview,
    customVisibilityPresets,
  } = state;

  const currentTab = effectiveSidebarTab || 'info';
  const isSwimlanes = layoutName === 'swimlanes';
  const unitsName = isSwimlanes ? 'Lanes' : 'Orbits';

  const tabs = useMemo<InspectorTabDef[]>(() => {
    const list: InspectorTabDef[] = [
      {
        id: 'info',
        label: 'Info',
        icon: <InfoIcon size={12} />,
        title: 'Inspect Selected Microservice, Database, or Edge',
      },
    ];
    if (hasOrbitLegend) {
      list.push({
        id: 'orbits',
        label: unitsName,
        icon: <LayersIcon size={12} />,
        badge: orbitLegendItems.length > 0 ? orbitLegendItems.length : undefined,
        title: isSwimlanes
          ? 'Swimlane Hierarchy and Column Arrangement'
          : 'Concentric Orbits Hierarchy and Tier Arrangement',
      });
    }
    list.push({
      id: 'visibility',
      label: 'Visibility',
      icon: <EyeIcon size={12} />,
      badge: hiddenCount > 0 ? hiddenCount : undefined,
      title: 'Visibility Filters, Entity Toggles, and Grouping',
    });
    list.push({
      id: 'settings',
      label: 'Settings',
      icon: <SettingsIcon size={12} />,
      title: 'Graph Geometry, Layout Spacing, Node & Edge Appearance Settings',
    });
    return list;
  }, [hasOrbitLegend, unitsName, orbitLegendItems.length, isSwimlanes, hiddenCount]);

  const customPresetsSlot =
    customVisibilityPresets && customVisibilityPresets.length > 0 ? (
      <>
        {customVisibilityPresets.map((preset) => (
          <button
            key={preset.id}
            type="button"
            className={`visibility-preset-item ${preset.isActive ? 'is-active' : ''}`}
            onClick={() => dispatch({ type: 'TOGGLE_CUSTOM_PRESET', presetId: preset.id })}
            title={preset.description || preset.label}
          >
            <div className="visibility-preset-main">
              {preset.icon && (
                <span className="visibility-preset-icon">
                  <OutlineIcon name={preset.icon} size={13} />
                </span>
              )}
              <div className="visibility-preset-text">
                <span className="visibility-preset-label">{preset.label}</span>
                {preset.description && (
                  <span className="visibility-preset-desc">{preset.description}</span>
                )}
              </div>
            </div>
            <div className={`visibility-preset-toggle ${preset.isActive ? 'is-on' : ''}`}>
              {preset.isActive ? 'ON' : 'OFF'}
            </div>
          </button>
        ))}
      </>
    ) : undefined;

  return (
    <>
      <InspectorShell
        contextTitle={state.hudTitle || 'Architecture Map'}
        contextSubtitle={state.hudLabel}
        tabs={tabs}
        activeTabId={currentTab}
        onSelectTab={(tab) =>
          dispatch({
            type: 'SET_SIDEBAR_TAB',
            tab: tab as 'info' | 'orbits' | 'visibility' | 'settings',
          })
        }
      >
        {currentTab === 'info' && (
          <div style={{ display: 'flex', flexDirection: 'column', flex: 1, minHeight: 0, overflow: 'hidden' }}>
            {inspectorOverview && (
              <InspectorStatStrip
                overview={inspectorOverview}
                onTriggerBanner={(presetId) =>
                  dispatch({ type: 'TRIGGER_OVERVIEW_BANNER', presetId })
                }
              />
            )}

            {!selectedNode && !selectedEdge && inspectorOverview ? (
              <InspectorOverviewCard
                overview={inspectorOverview}
                fallbackTitle={state.hudTitle || 'Overview'}
                hintText="Click any node, group, or connection edge on the canvas to inspect its architecture, calls, and relationships."
                onTriggerBanner={(presetId) =>
                  dispatch({ type: 'TRIGGER_OVERVIEW_BANNER', presetId })
                }
              />
            ) : (
              <DomainInspector
                selectedNode={selectedNode}
                selectedEdge={selectedEdge}
                nodeDetailMap={nodeDetailMap}
                rawEdges={rawEdges}
                isInspectorCollapsed={isInspectorCollapsed}
                onToggleCollapse={(collapsed) =>
                  dispatch({ type: 'SET_INSPECTOR_COLLAPSED', collapsed })
                }
                isEdgeInspectorCollapsed={isEdgeInspectorCollapsed}
                onToggleEdgeCollapse={(collapsed) =>
                  dispatch({ type: 'SET_EDGE_INSPECTOR_COLLAPSED', collapsed })
                }
                onSelectNode={(node) => dispatch({ type: 'SELECT_NODE', node })}
                onSelectNodeById={(id) => dispatch({ type: 'SELECT_NODE_BY_ID', id })}
                onSelectEdge={(edge) => dispatch({ type: 'SELECT_EDGE', edge })}
                onClearSelection={() => dispatch({ type: 'CLEAR_SELECTION' })}
                onClearGraphHighlight={() => dispatch({ type: 'CLEAR_GRAPH_HIGHLIGHT' })}
                onHideNode={(id) => dispatch({ type: 'HIDE_NODE', id })}
                onUngroupNode={(node) => dispatch({ type: 'UNGROUP_NODE', node })}
                isFocusActive={Boolean(state.isFocusActive)}
                onFocusNode={(node) => dispatch({ type: 'FOCUS_NODE', node })}
                onExpandNodeNeighbors={(node) =>
                  dispatch({ type: 'EXPAND_FOCUS_NEIGHBORS', node })
                }
                onOpenCluster={(node) => dispatch({ type: 'OPEN_CLUSTER', node })}
                onRemoveFromGroup={(groupId, memberId) =>
                  dispatch({ type: 'REMOVE_FROM_GROUP', groupId, memberId })
                }
                onFocusInFlow={(projectName) => dispatch({ type: 'FOCUS_IN_FLOW', projectName })}
                onOpenProjectMap={(projectName) =>
                  dispatch({ type: 'OPEN_PROJECT_MAP', projectName })
                }
                onOpenFile={(filePath, lineStart) =>
                  getVsCodeApi()?.postMessage({ type: 'OPEN_FILE', filePath, lineStart })
                }
                onOpenOverrideModal={(name) => {
                  setOverrideTargetService(name);
                  setOverrideModalOpen(true);
                }}
                docked
              />
            )}
          </div>
        )}

        {currentTab === 'orbits' && (
          <DomainOrbitsPanel
            hasOrbitLegend={hasOrbitLegend}
            orbitLegendItems={orbitLegendItems}
            orbitConfig={orbitConfig}
            defaultOrbitConfig={defaultOrbitConfig}
            hiddenOrbitTiers={hiddenOrbitTiers}
            layoutName={layoutName}
            onApplyOrbitConfig={(next, clearHiddenFor, resetHidden) =>
              dispatch({
                type: 'APPLY_ORBIT_CONFIG',
                next,
                clearHiddenFor: clearHiddenFor ? clearHiddenFor.map(Number) : [],
                resetHidden,
              })
            }
            onToggleOrbitVisibility={(levelIndex) =>
              dispatch({ type: 'TOGGLE_ORBIT_VISIBILITY', levelIndex })
            }
            onHighlightOrbitNodes={(nodeIds) =>
              dispatch({ type: 'HIGHLIGHT_ORBIT_NODES', nodeIds })
            }
            onClearOrbitHighlight={() => dispatch({ type: 'CLEAR_ORBIT_HIGHLIGHT' })}
            isMatrixMode={isMatrixMode}
          />
        )}

        {currentTab === 'visibility' && (
          <DomainVisibilityPanel
            nodeDetailMap={nodeDetailMap}
            rawEdges={rawEdges}
            echelonMap={echelonMap}
            hiddenNodeIds={hiddenNodeIds}
            hiddenTypes={hiddenTypes}
            hiddenOrbitTiers={hiddenOrbitTiers}
            hideSingleConnectionDbs={hideSingleConnectionDbs}
            muteFoundationLibEdges={muteFoundationLibEdges}
            hidePrivateLibs={hidePrivateLibs}
            hideFoundationLibs={hideFoundationLibs}
            hideIsolatedNodes={hideIsolatedNodes}
            showTransitiveEdges={showTransitiveEdges}
            counts={counts}
            onUnhideNode={(id) => dispatch({ type: 'UNHIDE_NODE', id })}
            onRestoreAll={() => dispatch({ type: 'RESTORE_ALL_HIDDEN' })}
            onToggleType={(kind) => dispatch({ type: 'TOGGLE_TYPE_VISIBILITY', kind })}
            onToggleSingleConnectionDbs={() => dispatch({ type: 'TOGGLE_SINGLE_CONN_DBS' })}
            onToggleMuteFoundationLibEdges={() => dispatch({ type: 'TOGGLE_MUTE_FOUNDATION_LIBS' })}
            onTogglePrivateLibs={() => dispatch({ type: 'TOGGLE_PRIVATE_LIBS' })}
            onToggleFoundationLibs={() => dispatch({ type: 'TOGGLE_FOUNDATION_LIBS' })}
            onToggleIsolatedNodes={() => dispatch({ type: 'TOGGLE_ISOLATED_NODES' })}
            onToggleTransitiveEdges={() => dispatch({ type: 'TOGGLE_TRANSITIVE_EDGES' })}
            isCollapsed={false}
            docked
            groupedTypes={groupedTypes}
            onToggleTypeGrouping={(kind) => dispatch({ type: 'TOGGLE_TYPE_GROUPING', kind })}
            customGroups={customGroups}
            onCreateCustomGroup={(name, nodeIds, rule) =>
              dispatch({ type: 'CREATE_CUSTOM_GROUP', name, nodeIds, rule })
            }
            onCreateCustomGroups={(groups) =>
              dispatch({ type: 'CREATE_CUSTOM_GROUPS', groups })
            }
            onToggleCustomGroupCollapse={(groupId) =>
              dispatch({ type: 'TOGGLE_CUSTOM_GROUP_COLLAPSE', groupId })
            }
            onDeleteCustomGroup={(groupId) =>
              dispatch({ type: 'DELETE_CUSTOM_GROUP', groupId })
            }
            onDeleteCustomGroupBatch={(batchId) =>
              dispatch({ type: 'DELETE_CUSTOM_GROUP_BATCH', batchId })
            }
            onSelectGroupNode={(groupId) => dispatch({ type: 'SELECT_NODE_BY_ID', id: groupId })}
            customPresetsSlot={customPresetsSlot}
          />
        )}

        {currentTab === 'settings' && (
          <DomainSettingsPanel
            layoutName={layoutName}
            onSetLayout={(name) => dispatch({ type: 'SET_LAYOUT', layoutName: name })}
            airFactor={state.airFactor ?? spacingFactor}
            orbitGapFactor={state.orbitGapFactor ?? 1.0}
            onApplyDensityPreset={(air, orbitGap) =>
              dispatch({ type: 'SET_DENSITY_PRESET', air, orbitGap })
            }
            autoRelayoutOnFilter={autoRelayoutOnFilter}
            onSetAutoRelayout={(enabled) => dispatch({ type: 'SET_AUTO_RELAYOUT', enabled })}
            onForceRelayout={() => dispatch({ type: 'FORCE_RELAYOUT' })}
            nodeContentMode={nodeContentMode}
            nodeSizingMode={nodeSizingMode}
            edgeCurveMode={edgeCurveMode}
            edgeLabelsOnHover={edgeLabelsOnHover}
            labelScale={state.labelScale ?? 1.0}
            nodeLabelMode={state.nodeLabelMode ?? 'show'}
            curveFactor={curveFactor}
            wheelSensitivity={wheelSensitivity}
            onSetNodeContentMode={(mode) => dispatch({ type: 'SET_NODE_CONTENT_MODE', mode })}
            onSetNodeSizingMode={(mode) => dispatch({ type: 'SET_NODE_SIZING_MODE', mode })}
            onSetEdgeCurveMode={(mode) => dispatch({ type: 'SET_EDGE_CURVE_MODE', mode })}
            onSetEdgeLabelsOnHover={(onHover) =>
              dispatch({ type: 'SET_EDGE_LABELS_ON_HOVER', onHover })
            }
            onSetLabelScale={(labelScale) =>
              dispatch({ type: 'SET_LABEL_SCALE', labelScale })
            }
            onSetNodeLabelMode={(mode) =>
              dispatch({ type: 'SET_NODE_LABEL_MODE', mode })
            }
            onSetCurveFactor={(factor) =>
              dispatch({ type: 'SET_CURVE_FACTOR', curveFactor: factor })
            }
            onSetWheelSensitivity={(sens) =>
              dispatch({ type: 'SET_WHEEL_SENSITIVITY', wheelSensitivity: sens })
            }
            isMatrixMode={isMatrixMode}
          />
        )}
      </InspectorShell>

      <DomainOverrideModal
        isOpen={overrideModalOpen}
        serviceName={overrideTargetService}
        currentDomain={selectedNode?.displayName}
        availableDomains={state.availableDomains}
        onSave={(svc, dom, ctx) =>
          dispatch({
            type: 'SET_DOMAIN_OVERRIDE',
            serviceName: svc,
            domain: dom,
            context: ctx,
            reset: false,
          })
        }
        onReset={(svc) =>
          dispatch({
            type: 'SET_DOMAIN_OVERRIDE',
            serviceName: svc,
            domain: '',
            reset: true,
          })
        }
        onClose={() => setOverrideModalOpen(false)}
      />
    </>
  );
};
