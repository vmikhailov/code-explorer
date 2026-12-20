import React, { useMemo, useState } from 'react';
import { GraphScopeOption, GraphSizeGuardResult } from '../utils/graphLimits';
import { getVsCodeApi } from '../vscodeApi';

const OutlineIcon: React.FC<{ size?: number; children: React.ReactNode }> = ({
  size = 14,
  children,
}) => (
  <svg
    width={size}
    height={size}
    viewBox="0 0 16 16"
    fill="none"
    stroke="currentColor"
    strokeWidth="1.4"
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
    style={{ flexShrink: 0, display: 'block' }}
  >
    {children}
  </svg>
);

const ShieldOutlineIcon: React.FC = () => (
  <OutlineIcon size={16}>
    <path d="M8 1.75L2.75 3.75V7.75C2.75 11.05 5 13.5 8 14.5C11 13.5 13.25 11.05 13.25 7.75V3.75L8 1.75Z" />
  </OutlineIcon>
);

const ClustersOutlineIcon: React.FC = () => (
  <OutlineIcon>
    <rect x="2" y="2" width="5" height="5" rx="1" />
    <rect x="9" y="2" width="5" height="5" rx="1" />
    <rect x="2" y="9" width="5" height="5" rx="1" />
    <rect x="9" y="9" width="5" height="5" rx="1" />
  </OutlineIcon>
);

const TableOutlineIcon: React.FC = () => (
  <OutlineIcon>
    <rect x="2" y="2.5" width="12" height="11" rx="1.2" />
    <line x1="2" y1="6" x2="14" y2="6" />
    <line x1="6.5" y1="6" x2="6.5" y2="13.5" />
    <line x1="2" y1="9.75" x2="14" y2="9.75" />
  </OutlineIcon>
);

const SlidersOutlineIcon: React.FC = () => (
  <OutlineIcon>
    <line x1="2.5" y1="4.5" x2="13.5" y2="4.5" />
    <circle cx="5.5" cy="4.5" r="1.5" />
    <line x1="2.5" y1="8" x2="13.5" y2="8" />
    <circle cx="10.5" cy="8" r="1.5" />
    <line x1="2.5" y1="11.5" x2="13.5" y2="11.5" />
    <circle cx="6.5" cy="11.5" r="1.5" />
  </OutlineIcon>
);

const AlertOutlineIcon: React.FC = () => (
  <OutlineIcon>
    <path d="M8 2.25L14 13H2L8 2.25Z" />
    <line x1="8" y1="6.25" x2="8" y2="9.5" />
    <circle cx="8" cy="11.3" r="0.5" fill="currentColor" stroke="none" />
  </OutlineIcon>
);

export interface GraphTooLargeGuardProps {
  guard: GraphSizeGuardResult;
  viewTitle: string;
  /** Optional list of selectable scopes (projects, workflows, zones) to drill down directly. */
  scopeOptions?: GraphScopeOption[];
  scopeLabel?: string;
  onSelectScope?: (scopeName: string) => void;
  /** Optional 1-click switch to server-side clustered mode (e.g., Domain Architecture). */
  onEnableClusters?: () => void;
  /** Optional 1-click switch to Node Grid paginated table. */
  onOpenNodeGrid?: () => void;
  /** Optional secondary custom action (e.g., "View Raw Mermaid Code"). */
  secondaryAction?: {
    label: string;
    onClick: () => void;
  };
  /** Explicit override to load & render anyway (with fast O(N log N) layout warning). */
  onLoadAnyway?: () => void;
  /** Optional custom guidance bullets. */
  hint?: string;
}

export const GraphTooLargeGuard: React.FC<GraphTooLargeGuardProps> = ({
  guard,
  viewTitle,
  scopeOptions,
  scopeLabel = 'project',
  onSelectScope,
  onEnableClusters,
  onOpenNodeGrid,
  secondaryAction,
  onLoadAnyway,
  hint,
}) => {
  const [scopeQuery, setScopeQuery] = useState('');

  const mergedScopes = useMemo<GraphScopeOption[]>(() => {
    const raw = scopeOptions && scopeOptions.length > 0 ? scopeOptions : guard.availableScopes;
    return raw || [];
  }, [scopeOptions, guard.availableScopes]);

  const filteredScopes = useMemo(() => {
    const q = scopeQuery.trim().toLowerCase();
    const list = q
      ? mergedScopes.filter(
          (s) =>
            s.name.toLowerCase().includes(q) ||
            s.id.toLowerCase().includes(q) ||
            (s.kind && s.kind.toLowerCase().includes(q))
        )
      : mergedScopes;
    return list.slice(0, 60);
  }, [mergedScopes, scopeQuery]);

  const handleOpenSettings = () => {
    getVsCodeApi()?.postMessage({ type: 'OPEN_GRAPH_SETTINGS' });
  };

  const handleDefaultOpenGrid = () => {
    if (onOpenNodeGrid) {
      onOpenNodeGrid();
      return;
    }
    getVsCodeApi()?.postMessage({ type: 'OPEN_VIEW', viewMode: 'grid' });
  };

  const nodesOverLimit = guard.maxNodes > 0 && guard.totalNodes > guard.maxNodes;
  const edgesOverLimit = guard.totalEdges !== null && guard.maxEdges > 0 && guard.totalEdges > guard.maxEdges;

  return (
    <div
      className="graph-too-large-guard"
      role="region"
      aria-label="Large graph protection"
      style={{
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        width: '100%',
        height: '100%',
        minHeight: 360,
        padding: 24,
        boxSizing: 'border-box',
        background: 'var(--vscode-editor-background, #1e1e1e)',
        overflowY: 'auto',
      }}
    >
      <div
        style={{
          maxWidth: 560,
          width: '100%',
          background: 'var(--vscode-sideBar-background, #252526)',
          border: '1px solid var(--vscode-panel-border, #3c3c3c)',
          borderRadius: 6,
          padding: '20px 22px',
          boxShadow: '0 4px 16px rgba(0, 0, 0, 0.22)',
          color: 'var(--vscode-foreground, #cccccc)',
          fontFamily: 'var(--vscode-font-family, system-ui, -apple-system, sans-serif)',
        }}
      >
        {/* Header */}
        <div style={{ display: 'flex', alignItems: 'flex-start', gap: 12, marginBottom: 14 }}>
          <div
            style={{
              width: 32,
              height: 32,
              borderRadius: 5,
              background: 'var(--vscode-editor-background, #1e1e1e)',
              border: '1px solid var(--vscode-panel-border, #3c3c3c)',
              color: 'var(--vscode-descriptionForeground, #9d9d9d)',
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'center',
              flexShrink: 0,
            }}
          >
            <ShieldOutlineIcon />
          </div>
          <div style={{ minWidth: 0, flex: 1 }}>
            <div
              style={{
                fontSize: 11,
                fontWeight: 600,
                textTransform: 'uppercase',
                letterSpacing: '0.05em',
                color: 'var(--vscode-descriptionForeground, #9d9d9d)',
                marginBottom: 2,
              }}
            >
              Large Graph Guard · {viewTitle}
            </div>
            <h2
              style={{
                margin: 0,
                fontSize: 15,
                fontWeight: 600,
                color: 'var(--vscode-foreground, #cccccc)',
              }}
            >
              Skipped automatic rendering to keep VS Code responsive
            </h2>
          </div>
        </div>

        {/* Metrics strip */}
        <div
          style={{
            display: 'flex',
            flexWrap: 'wrap',
            gap: 8,
            marginBottom: 14,
          }}
        >
          <span
            style={{
              padding: '3px 9px',
              borderRadius: 4,
              fontSize: 12,
              fontWeight: 500,
              background: 'var(--vscode-editor-background, #1e1e1e)',
              border: '1px solid var(--vscode-panel-border, #3c3c3c)',
              color: nodesOverLimit
                ? 'var(--vscode-foreground, #cccccc)'
                : 'var(--vscode-descriptionForeground, #9d9d9d)',
            }}
          >
            Nodes: {guard.totalNodes.toLocaleString()}
            {guard.maxNodes > 0 ? ` / ${guard.maxNodes.toLocaleString()} limit` : ''}
          </span>
          {guard.totalEdges !== null && (
            <span
              style={{
                padding: '3px 9px',
                borderRadius: 4,
                fontSize: 12,
                fontWeight: 500,
                background: 'var(--vscode-editor-background, #1e1e1e)',
                border: '1px solid var(--vscode-panel-border, #3c3c3c)',
                color: edgesOverLimit
                  ? 'var(--vscode-foreground, #cccccc)'
                  : 'var(--vscode-descriptionForeground, #9d9d9d)',
              }}
            >
              Edges: {guard.totalEdges.toLocaleString()}
              {guard.maxEdges > 0 ? ` / ${guard.maxEdges.toLocaleString()} limit` : ''}
            </span>
          )}
        </div>

        <p
          style={{
            margin: '0 0 14px',
            fontSize: 12.5,
            lineHeight: 1.5,
            color: 'var(--vscode-descriptionForeground, #9d9d9d)',
          }}
        >
          {guard.reason}
          {hint ? ` ${hint}` : ' Graphs this large are unreadable as a single hairball—pick a focused scope, cluster, or browse in a paginated table instead.'}
        </p>

        {/* Searchable Scope Picker when scopes are available */}
        {onSelectScope && mergedScopes.length > 0 && (
          <div
            style={{
              marginBottom: 16,
              padding: 12,
              borderRadius: 5,
              background: 'var(--vscode-editor-background, #1e1e1e)',
              border: '1px solid var(--vscode-panel-border, #3c3c3c)',
            }}
          >
            <div
              style={{
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'space-between',
                marginBottom: 8,
                fontSize: 12,
                fontWeight: 600,
                color: 'var(--vscode-foreground, #cccccc)',
              }}
            >
              <span>Focus on a single {scopeLabel} (1-hop neighborhood)</span>
              <span style={{ fontSize: 11, fontWeight: 400, color: 'var(--vscode-descriptionForeground, #9d9d9d)' }}>
                {mergedScopes.length.toLocaleString()} available
              </span>
            </div>
            <input
              type="text"
              value={scopeQuery}
              onChange={(e) => setScopeQuery(e.target.value)}
              placeholder={`Filter ${mergedScopes.length} ${scopeLabel}s by name...`}
              style={{
                width: '100%',
                boxSizing: 'border-box',
                padding: '6px 9px',
                fontSize: 12,
                borderRadius: 4,
                border: '1px solid var(--vscode-input-border, #3c3c3c)',
                background: 'var(--vscode-input-background, #2d2d30)',
                color: 'var(--vscode-input-foreground, #cccccc)',
                outline: 'none',
                marginBottom: 8,
              }}
            />
            <div
              style={{
                maxHeight: 168,
                overflowY: 'auto',
                display: 'flex',
                flexDirection: 'column',
                gap: 4,
              }}
            >
              {filteredScopes.length === 0 ? (
                <div style={{ fontSize: 11.5, color: 'var(--vscode-descriptionForeground, #9d9d9d)', padding: '6px 4px' }}>
                  No matching {scopeLabel}s for &ldquo;{scopeQuery}&rdquo;
                </div>
              ) : (
                filteredScopes.map((item) => (
                  <button
                    key={item.id}
                    type="button"
                    onClick={() => onSelectScope(item.name)}
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'space-between',
                      gap: 8,
                      width: '100%',
                      textAlign: 'left',
                      padding: '6px 9px',
                      borderRadius: 4,
                      border: '1px solid var(--vscode-panel-border, #333333)',
                      background: 'var(--vscode-sideBar-background, #252526)',
                      color: 'var(--vscode-foreground, #cccccc)',
                      fontSize: 12,
                      cursor: 'pointer',
                    }}
                    title={`Inspect ${item.name}`}
                  >
                    <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                      {item.name}
                    </span>
                    {item.kind && (
                      <span
                        style={{
                          fontSize: 10,
                          padding: '1px 6px',
                          borderRadius: 3,
                          background: 'var(--vscode-badge-background, #3a3d41)',
                          color: 'var(--vscode-badge-foreground, #cccccc)',
                          flexShrink: 0,
                        }}
                      >
                        {item.kind}
                      </span>
                    )}
                  </button>
                ))
              )}
              {mergedScopes.length > 60 && !scopeQuery.trim() && (
                <div style={{ fontSize: 11, color: 'var(--vscode-descriptionForeground, #9d9d9d)', padding: '4px 6px' }}>
                  Showing first 60 of {mergedScopes.length.toLocaleString()} — type above to search all.
                </div>
              )}
            </div>
          </div>
        )}

        {/* Primary & Secondary Actions */}
        <div
          style={{
            display: 'flex',
            flexWrap: 'wrap',
            alignItems: 'center',
            gap: 8,
            paddingTop: 4,
          }}
        >
          {guard.canCluster && onEnableClusters && (
            <button
              type="button"
              onClick={onEnableClusters}
              style={{
                display: 'inline-flex',
                alignItems: 'center',
                gap: 6,
                padding: '6px 12px',
                borderRadius: 4,
                border: '1px solid var(--vscode-panel-border, #454545)',
                background: 'var(--vscode-button-secondaryBackground, #3a3d41)',
                color: 'var(--vscode-button-secondaryForeground, #cccccc)',
                fontSize: 12,
                fontWeight: 500,
                cursor: 'pointer',
              }}
            >
              <ClustersOutlineIcon />
              <span>Switch to Clustered View</span>
            </button>
          )}

          <button
            type="button"
            onClick={handleDefaultOpenGrid}
            style={{
              display: 'inline-flex',
              alignItems: 'center',
              gap: 6,
              padding: '6px 12px',
              borderRadius: 4,
              border: '1px solid var(--vscode-panel-border, #454545)',
              background: 'var(--vscode-button-secondaryBackground, #3a3d41)',
              color: 'var(--vscode-button-secondaryForeground, #cccccc)',
              fontSize: 12,
              fontWeight: 500,
              cursor: 'pointer',
            }}
          >
            <TableOutlineIcon />
            <span>Open Node Grid (Table)</span>
          </button>

          {secondaryAction && (
            <button
              type="button"
              onClick={secondaryAction.onClick}
              style={{
                display: 'inline-flex',
                alignItems: 'center',
                gap: 6,
                padding: '6px 12px',
                borderRadius: 4,
                border: '1px solid var(--vscode-panel-border, #3c3c3c)',
                background: 'transparent',
                color: 'var(--vscode-foreground, #cccccc)',
                fontSize: 12,
                cursor: 'pointer',
              }}
            >
              <span>{secondaryAction.label}</span>
            </button>
          )}

          <button
            type="button"
            onClick={handleOpenSettings}
            style={{
              display: 'inline-flex',
              alignItems: 'center',
              gap: 6,
              padding: '6px 12px',
              borderRadius: 4,
              border: '1px solid var(--vscode-panel-border, #3c3c3c)',
              background: 'transparent',
              color: 'var(--vscode-descriptionForeground, #cccccc)',
              fontSize: 12,
              cursor: 'pointer',
            }}
            title="Open codeExplorer.graph.maxNodes and codeExplorer.graph.maxEdges settings"
          >
            <SlidersOutlineIcon />
            <span>Configure Limit</span>
          </button>

          {onLoadAnyway && (
            <button
              type="button"
              onClick={onLoadAnyway}
              style={{
                marginLeft: 'auto',
                display: 'inline-flex',
                alignItems: 'center',
                gap: 6,
                padding: '6px 12px',
                borderRadius: 4,
                border: '1px solid var(--vscode-panel-border, #3c3c3c)',
                background: 'transparent',
                color: 'var(--vscode-descriptionForeground, #cccccc)',
                fontSize: 12,
                fontWeight: 500,
                cursor: 'pointer',
              }}
              title="Render full graph using fast O(N log N) layout (may still be dense or slow)"
            >
              <AlertOutlineIcon />
              <span>Load anyway</span>
            </button>
          )}
        </div>
      </div>
    </div>
  );
};
