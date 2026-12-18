import React, { useMemo, useState } from 'react';
import { GraphScopeOption, GraphSizeGuardResult } from '../utils/graphLimits';
import { getVsCodeApi } from '../vscodeApi';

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
        background: 'radial-gradient(circle at top, rgba(30, 41, 59, 0.7), rgba(9, 13, 22, 0.96))',
        overflowY: 'auto',
      }}
    >
      <div
        style={{
          maxWidth: 580,
          width: '100%',
          background: 'rgba(15, 23, 42, 0.94)',
          border: '1px solid rgba(251, 191, 36, 0.35)',
          borderRadius: 12,
          padding: '22px 24px',
          boxShadow: '0 20px 50px rgba(0, 0, 0, 0.5)',
          color: '#e2e8f0',
          fontFamily: 'var(--vscode-font-family, system-ui, -apple-system, sans-serif)',
        }}
      >
        {/* Header */}
        <div style={{ display: 'flex', alignItems: 'flex-start', gap: 12, marginBottom: 14 }}>
          <div
            style={{
              width: 36,
              height: 36,
              borderRadius: 8,
              background: 'rgba(251, 191, 36, 0.14)',
              border: '1px solid rgba(251, 191, 36, 0.35)',
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'center',
              fontSize: 18,
              flexShrink: 0,
            }}
          >
            🛡️
          </div>
          <div style={{ minWidth: 0, flex: 1 }}>
            <div
              style={{
                fontSize: 11,
                fontWeight: 600,
                textTransform: 'uppercase',
                letterSpacing: '0.06em',
                color: '#fbbf24',
                marginBottom: 2,
              }}
            >
              Large Graph Guard · {viewTitle}
            </div>
            <h2 style={{ margin: 0, fontSize: 16, fontWeight: 700, color: '#f8fafc' }}>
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
              padding: '4px 10px',
              borderRadius: 6,
              fontSize: 12,
              fontWeight: 600,
              background:
                guard.maxNodes > 0 && guard.totalNodes > guard.maxNodes
                  ? 'rgba(239, 68, 68, 0.16)'
                  : 'rgba(56, 189, 248, 0.12)',
              border:
                guard.maxNodes > 0 && guard.totalNodes > guard.maxNodes
                  ? '1px solid rgba(248, 113, 113, 0.4)'
                  : '1px solid rgba(56, 189, 248, 0.25)',
              color:
                guard.maxNodes > 0 && guard.totalNodes > guard.maxNodes ? '#fca5a5' : '#bae6fd',
            }}
          >
            Nodes: {guard.totalNodes.toLocaleString()}
            {guard.maxNodes > 0 ? ` / ${guard.maxNodes.toLocaleString()} limit` : ''}
          </span>
          {guard.totalEdges !== null && (
            <span
              style={{
                padding: '4px 10px',
                borderRadius: 6,
                fontSize: 12,
                fontWeight: 600,
                background:
                  guard.maxEdges > 0 && guard.totalEdges > guard.maxEdges
                    ? 'rgba(239, 68, 68, 0.16)'
                    : 'rgba(148, 163, 184, 0.12)',
                border:
                  guard.maxEdges > 0 && guard.totalEdges > guard.maxEdges
                    ? '1px solid rgba(248, 113, 113, 0.4)'
                    : '1px solid rgba(148, 163, 184, 0.25)',
                color:
                  guard.maxEdges > 0 && guard.totalEdges > guard.maxEdges ? '#fca5a5' : '#cbd5e1',
              }}
            >
              Edges: {guard.totalEdges.toLocaleString()}
              {guard.maxEdges > 0 ? ` / ${guard.maxEdges.toLocaleString()} limit` : ''}
            </span>
          )}
          {guard.isServerGuarded && (
            <span
              style={{
                padding: '4px 10px',
                borderRadius: 6,
                fontSize: 11,
                fontWeight: 600,
                background: 'rgba(52, 211, 153, 0.12)',
                border: '1px solid rgba(52, 211, 153, 0.3)',
                color: '#6ee7b7',
              }}
              title="Stopped on the server before transmitting full graph payload"
            >
              ⚡ Blocked on server
            </span>
          )}
        </div>

        <p style={{ margin: '0 0 14px', fontSize: 12.5, lineHeight: 1.5, color: '#cbd5e1' }}>
          {guard.reason}
          {hint ? ` ${hint}` : ' Graphs this large are unreadable as a single hairball—pick a focused scope, cluster, or browse in a paginated table instead.'}
        </p>

        {/* Searchable Scope Picker when scopes are available */}
        {onSelectScope && mergedScopes.length > 0 && (
          <div
            style={{
              marginBottom: 16,
              padding: 12,
              borderRadius: 8,
              background: 'rgba(30, 41, 59, 0.65)',
              border: '1px solid rgba(56, 189, 248, 0.25)',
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
                color: '#e2e8f0',
              }}
            >
              <span>Focus on a single {scopeLabel} (1-hop neighborhood)</span>
              <span style={{ fontSize: 11, color: '#94a3b8' }}>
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
                padding: '7px 10px',
                fontSize: 12,
                borderRadius: 6,
                border: '1px solid rgba(148, 163, 184, 0.3)',
                background: 'rgba(15, 23, 42, 0.9)',
                color: '#f8fafc',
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
                <div style={{ fontSize: 11.5, color: '#94a3b8', padding: '6px 4px' }}>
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
                      padding: '6px 10px',
                      borderRadius: 5,
                      border: '1px solid rgba(148, 163, 184, 0.14)',
                      background: 'rgba(15, 23, 42, 0.7)',
                      color: '#f1f5f9',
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
                          borderRadius: 4,
                          background: 'rgba(56, 189, 248, 0.14)',
                          color: '#7dd3fc',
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
                <div style={{ fontSize: 11, color: '#94a3b8', padding: '4px 6px' }}>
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
                padding: '7px 14px',
                borderRadius: 6,
                border: 'none',
                background: '#0284c7',
                color: '#ffffff',
                fontSize: 12,
                fontWeight: 600,
                cursor: 'pointer',
              }}
            >
              🧩 Switch to Clustered View
            </button>
          )}

          <button
            type="button"
            onClick={handleDefaultOpenGrid}
            style={{
              padding: '7px 14px',
              borderRadius: 6,
              border: '1px solid rgba(56, 189, 248, 0.4)',
              background: 'rgba(56, 189, 248, 0.14)',
              color: '#bae6fd',
              fontSize: 12,
              fontWeight: 600,
              cursor: 'pointer',
            }}
          >
            📋 Open Node Grid (Table)
          </button>

          {secondaryAction && (
            <button
              type="button"
              onClick={secondaryAction.onClick}
              style={{
                padding: '7px 12px',
                borderRadius: 6,
                border: '1px solid rgba(148, 163, 184, 0.3)',
                background: 'rgba(30, 41, 59, 0.8)',
                color: '#e2e8f0',
                fontSize: 12,
                cursor: 'pointer',
              }}
            >
              {secondaryAction.label}
            </button>
          )}

          <button
            type="button"
            onClick={handleOpenSettings}
            style={{
              padding: '7px 12px',
              borderRadius: 6,
              border: '1px solid rgba(148, 163, 184, 0.3)',
              background: 'transparent',
              color: '#cbd5e1',
              fontSize: 12,
              cursor: 'pointer',
            }}
            title="Open codeExplorer.graph.maxNodes and codeExplorer.graph.maxEdges settings"
          >
            ⚙️ Configure Limit
          </button>

          {onLoadAnyway && (
            <button
              type="button"
              onClick={onLoadAnyway}
              style={{
                marginLeft: 'auto',
                padding: '7px 12px',
                borderRadius: 6,
                border: '1px solid rgba(251, 191, 36, 0.45)',
                background: 'rgba(251, 191, 36, 0.12)',
                color: '#fde68a',
                fontSize: 12,
                fontWeight: 600,
                cursor: 'pointer',
              }}
              title="Render full graph using fast O(N log N) layout (may still be dense or slow)"
            >
              ⚠️ Load anyway
            </button>
          )}
        </div>
      </div>
    </div>
  );
};
