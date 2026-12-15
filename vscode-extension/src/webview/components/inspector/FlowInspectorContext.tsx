import React, { useState, useMemo } from 'react';
import {
  FlowInspectorSyncedState,
  FlowInspectorAction,
  FlowInspectorConnectionRef,
} from './inspectorContext';
import {
  InspectorShell,
  InspectorStatStrip,
  InspectorOverviewCard,
  InspectorTabDef,
} from './InspectorShell';
import {
  InfoIcon,
  LayersIcon,
  EyeIcon,
  CopyIcon,
  CheckIcon,
  ExternalLinkIcon,
  XIcon,
} from '../Icons';

export interface FlowInspectorContextProps {
  state: FlowInspectorSyncedState;
  dispatch: (action: FlowInspectorAction) => void;
}

const ConnectionRefList: React.FC<{
  title: string;
  items: FlowInspectorConnectionRef[];
  emptyText: string;
  onSelect: (id: string) => void;
}> = ({ title, items, emptyText, onSelect }) => (
  <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
    <div
      style={{
        fontSize: 10.5,
        fontWeight: 700,
        textTransform: 'uppercase',
        letterSpacing: '0.4px',
        color: 'var(--vscode-descriptionForeground, #94a3b8)',
      }}
    >
      {title} ({items.length})
    </div>
    {items.length === 0 ? (
      <div style={{ fontSize: 11, color: '#64748b', fontStyle: 'italic' }}>{emptyText}</div>
    ) : (
      <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
        {items.map((item) => (
          <button
            key={`${item.id}-${item.relationLabel}`}
            type="button"
            onClick={() => onSelect(item.id)}
            style={{
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'space-between',
              gap: 8,
              padding: '6px 8px',
              borderRadius: 6,
              border: '1px solid var(--vscode-panel-border, rgba(255,255,255,0.08))',
              background: 'rgba(255,255,255,0.03)',
              color: 'var(--vscode-sideBar-foreground, #e2e8f0)',
              cursor: 'pointer',
              textAlign: 'left',
              width: '100%',
            }}
            title={`Focus ${item.name}`}
          >
            <div style={{ minWidth: 0, flex: 1 }}>
              <div
                style={{
                  fontSize: 12,
                  fontWeight: 600,
                  overflow: 'hidden',
                  textOverflow: 'ellipsis',
                  whiteSpace: 'nowrap',
                }}
              >
                {item.name}
              </div>
              <div style={{ fontSize: 10, color: '#94a3b8', fontFamily: 'monospace' }}>
                {item.relationLabel}
              </div>
            </div>
            <span
              className="project-badge"
              style={{
                backgroundColor: `${item.badgeColor}18`,
                color: item.badgeColor,
                borderColor: `${item.badgeColor}44`,
                flexShrink: 0,
              }}
            >
              {item.badgeLabel}
            </span>
          </button>
        ))}
      </div>
    )}
  </div>
);

/**
 * Contextual Inspector renderer for Flow DAG views (CI/CD Pipelines,
 * Infrastructure Map, Data Lineage). Reuses `InspectorShell`, `InspectorStatStrip`,
 * and `InspectorOverviewCard`.
 */
export const FlowInspectorContext: React.FC<FlowInspectorContextProps> = ({
  state,
  dispatch,
}) => {
  const [activeTab, setActiveTab] = useState<'info' | 'groups' | 'filters'>('info');
  const [groupFilter, setGroupFilter] = useState('');
  const [copiedName, setCopiedName] = useState(false);

  const hasGroups = state.groups.length > 1;
  const effectiveTab = activeTab === 'groups' && !hasGroups ? 'info' : activeTab;

  const tabs = useMemo<InspectorTabDef[]>(() => {
    const list: InspectorTabDef[] = [
      { id: 'info', label: 'Info', icon: <InfoIcon size={12} />, title: 'Overview & Selected Node' },
    ];
    if (hasGroups) {
      list.push({
        id: 'groups',
        label: state.groupsLabel || 'Items',
        icon: <LayersIcon size={12} />,
        badge: state.groups.length,
        title: `Switch active ${state.groupsLabel || 'item'}`,
      });
    }
    const disabledFilterCount = state.filters.filter((f) => !f.active).length;
    list.push({
      id: 'filters',
      label: 'Filters',
      icon: <EyeIcon size={12} />,
      badge: disabledFilterCount > 0 ? disabledFilterCount : undefined,
      title: 'Edge visibility & card display options',
    });
    return list;
  }, [hasGroups, state.groups.length, state.groupsLabel, state.filters]);

  const filteredGroups = useMemo(() => {
    const q = groupFilter.trim().toLowerCase();
    if (!q) return state.groups;
    return state.groups.filter(
      (g) =>
        g.label.toLowerCase().includes(q) ||
        (g.sublabel && g.sublabel.toLowerCase().includes(q))
    );
  }, [state.groups, groupFilter]);

  const handleCopy = (text: string) => {
    navigator.clipboard?.writeText(text).catch(() => {});
    setCopiedName(true);
    setTimeout(() => setCopiedName(false), 1400);
  };

  return (
    <InspectorShell
      contextTitle={state.hudTitle}
      contextSubtitle={state.hudLabel}
      tabs={tabs}
      activeTabId={effectiveTab}
      onSelectTab={(id) => setActiveTab(id as 'info' | 'groups' | 'filters')}
    >
      {effectiveTab === 'info' && (
        <div style={{ display: 'flex', flexDirection: 'column', flex: 1, minHeight: 0, overflow: 'hidden' }}>
          <InspectorStatStrip overview={state.overview} />

          {!state.selectedNode ? (
            <InspectorOverviewCard
              overview={state.overview}
              fallbackTitle={state.hudTitle}
              hintText="Click any card on the canvas to highlight its upstream/downstream chain and inspect its connections here."
            />
          ) : (
            <div style={{ flex: 1, overflowY: 'auto', padding: 12, display: 'flex', flexDirection: 'column', gap: 14 }}>
              {/* Selected Card Header */}
              <div
                style={{
                  borderRadius: 8,
                  border: '1px solid var(--vscode-panel-border, rgba(255,255,255,0.1))',
                  background: 'rgba(255,255,255,0.03)',
                  padding: 10,
                  display: 'flex',
                  flexDirection: 'column',
                  gap: 8,
                }}
              >
                <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6 }}>
                  <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                    <span
                      className="project-badge"
                      style={{
                        backgroundColor: `${state.selectedNode.badgeColor}18`,
                        color: state.selectedNode.badgeColor,
                        borderColor: `${state.selectedNode.badgeColor}44`,
                      }}
                    >
                      {state.selectedNode.badgeLabel}
                    </span>
                    {state.selectedNode.secondaryBadge && (
                      <span
                        className="project-badge"
                        style={{
                          backgroundColor: '#64748b18',
                          color: '#94a3b8',
                          borderColor: '#64748b33',
                        }}
                      >
                        {state.selectedNode.secondaryBadge}
                      </span>
                    )}
                  </div>
                  <div style={{ display: 'flex', alignItems: 'center', gap: 4 }}>
                    <button
                      type="button"
                      className="card-icon-link"
                      onClick={() => handleCopy(state.selectedNode!.name)}
                      title="Copy name"
                    >
                      {copiedName ? <CheckIcon size={12} /> : <CopyIcon size={12} />}
                    </button>
                    <button
                      type="button"
                      className="card-icon-link"
                      onClick={() => dispatch({ type: 'FLOW_SELECT_NODE', nodeId: null })}
                      title="Clear selection"
                    >
                      <XIcon size={12} />
                    </button>
                  </div>
                </div>

                <div style={{ fontSize: 13.5, fontWeight: 700, wordBreak: 'break-word' }}>
                  {state.selectedNode.name}
                </div>

                {state.selectedNode.filePath && (
                  <button
                    type="button"
                    onClick={() =>
                      dispatch({
                        type: 'FLOW_OPEN_FILE',
                        filePath: state.selectedNode!.filePath!,
                        lineStart: state.selectedNode!.lineStart,
                      })
                    }
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      gap: 6,
                      padding: '5px 8px',
                      borderRadius: 5,
                      border: '1px solid rgba(56, 189, 248, 0.35)',
                      background: 'rgba(56, 189, 248, 0.1)',
                      color: '#38bdf8',
                      fontSize: 11,
                      fontFamily: 'monospace',
                      cursor: 'pointer',
                      textAlign: 'left',
                      wordBreak: 'break-all',
                    }}
                    title="Open source file"
                  >
                    <ExternalLinkIcon size={12} />
                    <span>{state.selectedNode.filePath}</span>
                  </button>
                )}
              </div>

              {/* Upstream & Downstream Connections */}
              <ConnectionRefList
                title="Upstream (Needs / Inputs)"
                items={state.upstream}
                emptyText="Root entry — no upstream dependencies."
                onSelect={(id) => dispatch({ type: 'FLOW_SELECT_NODE', nodeId: id })}
              />

              <ConnectionRefList
                title="Downstream (Triggers / Targets)"
                items={state.downstream}
                emptyText="Terminal step — no downstream targets."
                onSelect={(id) => dispatch({ type: 'FLOW_SELECT_NODE', nodeId: id })}
              />

              {/* Properties */}
              {state.selectedNode.properties.length > 0 && (
                <div style={{ display: 'flex', flexDirection: 'column', gap: 5 }}>
                  <div
                    style={{
                      fontSize: 10.5,
                      fontWeight: 700,
                      textTransform: 'uppercase',
                      letterSpacing: '0.4px',
                      color: 'var(--vscode-descriptionForeground, #94a3b8)',
                    }}
                  >
                    Properties ({state.selectedNode.properties.length})
                  </div>
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                    {state.selectedNode.properties.map((p) => (
                      <div
                        key={p.key}
                        style={{
                          display: 'flex',
                          justifyContent: 'space-between',
                          gap: 8,
                          fontSize: 11,
                          padding: '4px 6px',
                          borderRadius: 4,
                          background: 'rgba(255,255,255,0.025)',
                          fontFamily: 'monospace',
                        }}
                      >
                        <span style={{ color: '#94a3b8' }}>{p.key}</span>
                        <span style={{ color: '#e2e8f0', textAlign: 'right', wordBreak: 'break-all' }}>
                          {p.value}
                        </span>
                      </div>
                    ))}
                  </div>
                </div>
              )}
            </div>
          )}
        </div>
      )}

      {effectiveTab === 'groups' && (
        <div style={{ flex: 1, display: 'flex', flexDirection: 'column', padding: 10, gap: 8, overflow: 'hidden' }}>
          <input
            type="text"
            value={groupFilter}
            onChange={(e) => setGroupFilter(e.target.value)}
            placeholder={`Search ${state.groups.length} ${(state.groupsLabel || 'items').toLowerCase()}...`}
            style={{
              width: '100%',
              boxSizing: 'border-box',
              padding: '6px 8px',
              borderRadius: 5,
              border: '1px solid var(--vscode-input-border, #334155)',
              background: 'var(--vscode-input-background, #0f172a)',
              color: 'var(--vscode-input-foreground, #e2e8f0)',
              fontSize: 12,
              outline: 'none',
            }}
          />
          <div style={{ flex: 1, overflowY: 'auto', display: 'flex', flexDirection: 'column', gap: 5 }}>
            {filteredGroups.map((g) => (
              <button
                key={g.id}
                type="button"
                onClick={() => dispatch({ type: 'FLOW_SELECT_GROUP', groupId: g.id })}
                style={{
                  textAlign: 'left',
                  padding: '7px 9px',
                  borderRadius: 6,
                  border: `1.5px solid ${g.active ? '#c084fc' : 'rgba(255,255,255,0.08)'}`,
                  background: g.active ? 'rgba(192, 132, 252, 0.14)' : 'rgba(255,255,255,0.03)',
                  color: 'var(--vscode-sideBar-foreground, #e2e8f0)',
                  cursor: 'pointer',
                }}
              >
                <div style={{ fontSize: 12, fontWeight: 600, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                  {g.label}
                </div>
                {g.sublabel && (
                  <div style={{ fontSize: 10.5, color: '#94a3b8', marginTop: 2, fontFamily: 'monospace' }}>
                    {g.sublabel}
                  </div>
                )}
              </button>
            ))}
          </div>
        </div>
      )}

      {effectiveTab === 'filters' && (
        <div style={{ flex: 1, overflowY: 'auto', padding: 12, display: 'flex', flexDirection: 'column', gap: 14 }}>
          <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
            <div style={{ fontSize: 10.5, fontWeight: 700, textTransform: 'uppercase', color: '#94a3b8' }}>
              Connection Types
            </div>
            {state.filters.map((f) => (
              <label
                key={f.id}
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: 8,
                  padding: '6px 8px',
                  borderRadius: 6,
                  background: 'rgba(255,255,255,0.03)',
                  cursor: 'pointer',
                  fontSize: 12,
                }}
              >
                <input
                  type="checkbox"
                  checked={f.active}
                  onChange={() => dispatch({ type: 'FLOW_TOGGLE_EDGE_TYPE', category: f.id })}
                />
                <span style={{ width: 10, height: 10, borderRadius: '50%', background: f.color, flexShrink: 0 }} />
                <span>{f.label}</span>
              </label>
            ))}
          </div>

          {state.allowTransitiveReduction && (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
              <div style={{ fontSize: 10.5, fontWeight: 700, textTransform: 'uppercase', color: '#94a3b8' }}>
                Graph Simplification
              </div>
              <label
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: 8,
                  padding: '6px 8px',
                  borderRadius: 6,
                  background: 'rgba(255,255,255,0.03)',
                  cursor: 'pointer',
                  fontSize: 12,
                }}
              >
                <input
                  type="checkbox"
                  checked={state.hideTransitive}
                  onChange={() => dispatch({ type: 'FLOW_TOGGLE_TRANSITIVE' })}
                />
                <span>Hide transitive shortcut edges</span>
              </label>
            </div>
          )}

          <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
            <div style={{ fontSize: 10.5, fontWeight: 700, textTransform: 'uppercase', color: '#94a3b8' }}>
              Canvas Actions
            </div>
            <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
              <button
                type="button"
                className="hud-action-btn"
                style={{ padding: '5px 10px', borderRadius: 5, border: '1px solid rgba(255,255,255,0.15)', background: 'rgba(255,255,255,0.06)', color: '#e2e8f0', cursor: 'pointer', fontSize: 11.5 }}
                onClick={() => dispatch({ type: 'FLOW_SET_ALL_EXPANDED', expanded: !state.allCardsExpanded })}
              >
                {state.allCardsExpanded ? 'Collapse Cards' : 'Expand Cards'}
              </button>
              <button
                type="button"
                className="hud-action-btn"
                style={{ padding: '5px 10px', borderRadius: 5, border: '1px solid rgba(255,255,255,0.15)', background: 'rgba(255,255,255,0.06)', color: '#e2e8f0', cursor: 'pointer', fontSize: 11.5 }}
                onClick={() => dispatch({ type: 'FLOW_FIT_VIEW' })}
              >
                Fit View
              </button>
              <button
                type="button"
                className="hud-action-btn"
                style={{ padding: '5px 10px', borderRadius: 5, border: '1px solid rgba(255,255,255,0.15)', background: 'rgba(255,255,255,0.06)', color: '#e2e8f0', cursor: 'pointer', fontSize: 11.5 }}
                onClick={() => dispatch({ type: 'FLOW_REFRESH' })}
              >
                Refresh
              </button>
            </div>
          </div>
        </div>
      )}
    </InspectorShell>
  );
};
