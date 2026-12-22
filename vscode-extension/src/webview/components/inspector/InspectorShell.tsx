import React from 'react';
import { getVsCodeApi } from '../../vscodeApi';
import type { InspectorOverviewState } from './inspectorContext';
import { FolderOpenIcon, Orbit3DIcon } from '../Icons';

export interface InspectorTabDef {
  id: string;
  label: string;
  icon?: React.ReactNode;
  badge?: string | number;
  title?: string;
}

export interface InspectorShellProps {
  contextTitle?: string;
  contextSubtitle?: string;
  tabs: InspectorTabDef[];
  activeTabId: string;
  onSelectTab: (tabId: string) => void;
  children: React.ReactNode;
}

/**
 * Shared contextual Inspector sidebar shell (single source of truth for chrome,
 * tab bar, and scroll container across Architecture, Flow/CI-CD, and Ontology modes).
 */
export const InspectorShell: React.FC<InspectorShellProps> = ({
  contextTitle,
  contextSubtitle,
  tabs,
  activeTabId,
  onSelectTab,
  children,
}) => (
  <div
    className="domain-dock-panel-right"
    style={{
      display: 'flex',
      flexDirection: 'column',
      width: '100%',
      height: '100vh',
      minHeight: 0,
      background: 'var(--vscode-sideBar-background, #181818)',
      overflow: 'hidden',
    }}
  >
    {/* Active View Context Banner */}
    <div
      style={{
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'space-between',
        padding: '6px 10px',
        background: 'var(--vscode-sideBarSectionHeader-background, rgba(255, 255, 255, 0.03))',
        borderBottom: '1px solid var(--vscode-sideBar-border, var(--vscode-widget-border, rgba(255, 255, 255, 0.08)))',
        fontSize: '11px',
        flexShrink: 0,
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', gap: '6px', minWidth: 0 }}>
        <span
          style={{
            color: '#38bdf8',
            fontWeight: 700,
            whiteSpace: 'nowrap',
            overflow: 'hidden',
            textOverflow: 'ellipsis',
          }}
          title={contextTitle}
        >
          {contextTitle || 'Inspector'}
        </span>
        {contextSubtitle && (
          <span
            style={{
              color: '#64748b',
              fontSize: '10px',
              whiteSpace: 'nowrap',
              overflow: 'hidden',
              textOverflow: 'ellipsis',
            }}
            title={contextSubtitle}
          >
            • {contextSubtitle}
          </span>
        )}
      </div>
    </div>

    {/* Dynamic Contextual Tab Switcher */}
    {tabs.length > 0 && (
      <div className="domain-sidebar-tab-bar" style={{ flexShrink: 0 }}>
        <div className="domain-sidebar-tabs" style={{ width: '100%' }}>
          {tabs.map((tab) => (
            <button
              key={tab.id}
              type="button"
              className={`domain-sidebar-tab ${activeTabId === tab.id ? 'is-active' : ''}`}
              onClick={() => onSelectTab(tab.id)}
              title={tab.title || tab.label}
            >
              {tab.icon}
              <span>{tab.label}</span>
              {tab.badge !== undefined && tab.badge !== '' && (
                <span className="tab-badge">{tab.badge}</span>
              )}
            </button>
          ))}
        </div>
      </div>
    )}

    {/* Tab Content Body */}
    <div style={{ flex: 1, minHeight: 0, display: 'flex', flexDirection: 'column', overflow: 'hidden' }}>
      {children}
    </div>
  </div>
);

export const InspectorStatStrip: React.FC<{
  overview: InspectorOverviewState;
  onTriggerBanner?: (presetId?: string) => void;
}> = ({ overview, onTriggerBanner }) => {
  if (!overview.metrics || overview.metrics.length === 0) return null;
  return (
    <div className="inspector-project-stat-strip">
      {overview.metrics.map((m) => (
        <span key={m.label} className="pm-chip" title={m.label}>
          {m.value} {m.label.toLowerCase()}
        </span>
      ))}
      {overview.actionBanner && onTriggerBanner && (
        <button
          type="button"
          className={`pm-chip pm-chip-warning ${overview.actionBanner.isActive ? 'is-active' : ''}`}
          onClick={() => onTriggerBanner(overview.actionBanner?.presetId)}
          title={overview.actionBanner.text}
        >
          {overview.actionBanner.text}
        </button>
      )}
    </div>
  );
};

export const InspectorOverviewCard: React.FC<{
  overview: InspectorOverviewState;
  fallbackTitle?: string;
  hintText?: string;
  onTriggerBanner?: (presetId?: string) => void;
}> = ({
  overview,
  fallbackTitle = 'Overview',
  hintText = 'Click any node, group, or connection edge on the canvas to inspect its details and relationships.',
  onTriggerBanner,
}) => (
  <div className="inspector-project-overview">
    <div className="inspector-project-card">
      <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
        <span style={{ display: 'inline-flex', alignItems: 'center', color: '#94a3b8' }}>
          {overview.icon ? overview.icon : <FolderOpenIcon size={20} />}
        </span>
        <div style={{ minWidth: 0, flex: 1 }}>
          <h4
            style={{
              margin: 0,
              fontSize: 13,
              fontWeight: 700,
              color: 'var(--vscode-sideBar-foreground, #f1f5f9)',
              whiteSpace: 'nowrap',
              overflow: 'hidden',
              textOverflow: 'ellipsis',
            }}
          >
            {overview.title || fallbackTitle}
          </h4>
          {overview.subtitle && (
            <span style={{ fontSize: 11, color: 'var(--vscode-descriptionForeground, #94a3b8)' }}>
              {overview.subtitle}
            </span>
          )}
        </div>
      </div>

      {overview.metrics.length > 0 && (
        <div className="inspector-stat-grid">
          {overview.metrics.map((m, idx) => {
            const defaultColors = ['#38bdf8', '#a78bfa', '#34d399', '#f472b6'];
            const color = m.color || defaultColors[idx % defaultColors.length];
            return (
              <div key={m.label} className="inspector-stat-cell">
                <span className="inspector-stat-val" style={{ color }}>
                  {m.value}
                </span>
                <span className="inspector-stat-lbl">{m.label}</span>
              </div>
            );
          })}
        </div>
      )}

      {overview.actionBanner && onTriggerBanner && (
        <button
          type="button"
          onClick={() => onTriggerBanner(overview.actionBanner?.presetId)}
          style={{
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            padding: '8px 10px',
            borderRadius: 6,
            border: '1px solid',
            borderColor: overview.actionBanner.isActive
              ? '#f59e0b'
              : 'rgba(245, 158, 11, 0.35)',
            background: overview.actionBanner.isActive
              ? 'rgba(245, 158, 11, 0.2)'
              : 'rgba(245, 158, 11, 0.06)',
            cursor: 'pointer',
            color: '#fbbf24',
            width: '100%',
            textAlign: 'left',
            boxSizing: 'border-box',
          }}
          title={overview.actionBanner.text}
        >
          <span style={{ fontSize: 11, fontWeight: 600 }}>{overview.actionBanner.text}</span>
          <span
            style={{
              fontSize: 9.5,
              fontWeight: 700,
              padding: '2px 6px',
              borderRadius: 3,
              background: overview.actionBanner.isActive ? '#f59e0b' : 'rgba(255, 255, 255, 0.1)',
              color: overview.actionBanner.isActive ? '#1e1e1e' : '#fbbf24',
            }}
          >
            {overview.actionBanner.actionLabel}
          </span>
        </button>
      )}

      <p
        style={{
          margin: '4px 0 0 0',
          fontSize: 11,
          lineHeight: 1.5,
          color: 'var(--vscode-descriptionForeground, #94a3b8)',
        }}
      >
        {hintText}
      </p>
    </div>
  </div>
);

export const InspectorEmptyState: React.FC = () => (
  <div
    style={{
      display: 'flex',
      flexDirection: 'column',
      alignItems: 'center',
      justifyContent: 'center',
      height: '100vh',
      padding: '24px 16px',
      textAlign: 'center',
      color: 'var(--vscode-sideBar-foreground, #94a3b8)',
      background: 'var(--vscode-sideBar-background, #181818)',
      gap: '12px',
    }}
  >
    <div style={{ opacity: 0.75, color: '#94a3b8' }}><Orbit3DIcon size={28} /></div>
    <div style={{ fontSize: '13px', fontWeight: 600, color: '#e2e8f0' }}>
      Graph Inspector &amp; Settings
    </div>
    <div style={{ fontSize: '11.5px', lineHeight: 1.5, maxWidth: '240px' }}>
      Open Architecture Map, Project Map, CI/CD Pipelines, or Ontology Map to inspect nodes, configure views, and adjust settings here.
    </div>
    <button
      type="button"
      className="domain-hud-btn"
      style={{ marginTop: '4px', padding: '6px 12px', fontSize: '11.5px' }}
      onClick={() => getVsCodeApi()?.postMessage({ type: 'OPEN_VIEW', viewMode: 'semantic' })}
    >
      Open Architecture Map
    </button>
    <button
      type="button"
      className="domain-hud-btn"
      style={{ padding: '4px 10px', fontSize: '10.5px', opacity: 0.8 }}
      onClick={() => getVsCodeApi()?.postMessage({ type: 'MOVE_INSPECTOR_VIEW' })}
      title="Move this panel to the Secondary Side Bar (Right, next to AI Chat) or Primary Side Bar"
    >
      ⇄ Move Panel Location...
    </button>
  </div>
);
