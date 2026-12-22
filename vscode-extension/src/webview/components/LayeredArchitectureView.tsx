import React, { useState, useMemo, useEffect, useRef } from 'react';
import { GraphData, GraphNode } from '../../../../proto/types';
import { LayerDefinition, getLayersFromGraph } from '../layers';
import { getNodePresentation } from '../nodePresentation';
import { PlusIcon, MinusIcon, PackageIcon, GitBranchIcon, FileTextIcon } from './Icons';

const AUTO_COLLAPSE_LAYER_THRESHOLD = 40;

export interface LayeredArchitectureViewProps {
  graph: GraphData | null;
  onOpenFile: (filePath: string, lineStart?: number) => void;
  onFocusInFlow: (projectName: string) => void;
  showTests: boolean;
  collapsedLayers?: Set<string>;
  onToggleLayer?: (layerId: string) => void;
  onSelectNode?: (node: GraphNode | null) => void;
  selectedNodeId?: string;
}

export const LayeredArchitectureView: React.FC<LayeredArchitectureViewProps> = ({
  graph,
  onOpenFile,
  onFocusInFlow,
  showTests,
  collapsedLayers: collapsedLayersProp,
  onToggleLayer: onToggleLayerProp,
  onSelectNode,
  selectedNodeId,
}) => {
  const [localCollapsedLayers, setLocalCollapsedLayers] = useState<Set<string>>(new Set());
  const [filterQuery, setFilterQuery] = useState<string>('');
  const autoCollapsedGraphRef = useRef<GraphData | null>(null);
  const collapsedLayers = collapsedLayersProp !== undefined ? collapsedLayersProp : localCollapsedLayers;

  // Parse layers from metadata or use default
  const layerDefs = useMemo(() => getLayersFromGraph(graph), [graph]);

  // Group nodes by layerId
  const nodesByLayer = useMemo(() => {
    const map = new Map<string, GraphNode[]>();
    for (const def of layerDefs) {
      map.set(def.layerId, []);
    }

    const q = filterQuery.trim().toLowerCase();
    const seenNodeIds = new Set<string>();
    for (const node of graph?.nodes || []) {
      const lowerId = node.id.toLowerCase();
      if (seenNodeIds.has(lowerId) || node.kind === 'Package') continue;
      seenNodeIds.add(lowerId);

      if (q) {
        const hay = `${node.name || ''} ${node.displayName || ''} ${node.kind || ''} ${node.properties?.framework || ''}`.toLowerCase();
        if (!hay.includes(q)) continue;
      }

      const rawLayerId = node.properties?.layerId || node.properties?.layer || 'layer_components';
      const layerId = map.has(rawLayerId) ? rawLayerId : 'layer_components';
      const list = map.get(layerId) || [];
      list.push(node);
      map.set(layerId, list);
    }

    return map;
  }, [graph, layerDefs, filterQuery]);

  // Auto-collapse very large tiers (>40 items) on initial graph load to keep 600+ project workspaces snappy
  useEffect(() => {
    if (!graph || autoCollapsedGraphRef.current === graph || filterQuery.trim()) return;
    autoCollapsedGraphRef.current = graph;
    const largeLayerIds: string[] = [];
    for (const [lid, list] of nodesByLayer.entries()) {
      if (list.length > AUTO_COLLAPSE_LAYER_THRESHOLD) {
        largeLayerIds.push(lid);
      }
    }
    if (largeLayerIds.length === 0) return;
    if (onToggleLayerProp) {
      for (const lid of largeLayerIds) {
        if (!collapsedLayers.has(lid)) {
          onToggleLayerProp(lid);
        }
      }
    } else {
      setLocalCollapsedLayers((prev) => {
        const next = new Set(prev);
        for (const lid of largeLayerIds) next.add(lid);
        return next;
      });
    }
  }, [graph, nodesByLayer, filterQuery, collapsedLayers, onToggleLayerProp]);

  // Dependency count maps for badges
  const { incomingCounts, outgoingCounts } = useMemo(() => {
    const inc: Record<string, number> = {};
    const out: Record<string, number> = {};
    for (const edge of graph?.edges || []) {
      out[edge.source] = (out[edge.source] || 0) + 1;
      inc[edge.target] = (inc[edge.target] || 0) + 1;
    }
    return { incomingCounts: inc, outgoingCounts: out };
  }, [graph]);

  const localToggleLayer = (layerId: string) => {
    setLocalCollapsedLayers((prev) => {
      const next = new Set(prev);
      if (next.has(layerId)) {
        next.delete(layerId);
      } else {
        next.add(layerId);
      }
      return next;
    });
  };

  const toggleLayer = onToggleLayerProp || localToggleLayer;

  const collapseAll = () => {
    if (onToggleLayerProp) {
      for (const l of layerDefs) {
        if (!collapsedLayers.has(l.layerId)) {
          onToggleLayerProp(l.layerId);
        }
      }
    } else {
      setLocalCollapsedLayers(new Set(layerDefs.map((l) => l.layerId)));
    }
  };

  const expandAll = () => {
    if (onToggleLayerProp) {
      for (const l of layerDefs) {
        if (collapsedLayers.has(l.layerId)) {
          onToggleLayerProp(l.layerId);
        }
      }
    } else {
      setLocalCollapsedLayers(new Set());
    }
  };

  const visibleLayers = layerDefs.filter((l) => showTests || l.layerId !== 'layer_tests');

  return (
    <div className="layers-view-container">
      {/* Top Quick Actions Bar */}
      <div className="layers-quick-actions">
        <div className="layer-stats-info">
          <span>Architectural Tiers: <strong>{visibleLayers.length}</strong></span>
          <span>•</span>
          <span>Total Projects &amp; DBs: <strong>{graph?.nodes?.length || 0}</strong></span>
        </div>
        <div className="layers-action-buttons">
          <input
            type="text"
            value={filterQuery}
            onChange={(e) => setFilterQuery(e.target.value)}
            placeholder="Filter tiers..."
            style={{
              height: 24,
              padding: '0 8px',
              fontSize: 11,
              borderRadius: 4,
              border: '1px solid var(--vscode-input-border, rgba(148, 163, 184, 0.3))',
              background: 'var(--vscode-input-background, rgba(15, 23, 42, 0.8))',
              color: 'var(--vscode-input-foreground, #f8fafc)',
              outline: 'none',
              width: 150,
            }}
          />
          <button className="small-action-btn" onClick={expandAll} title="Expand all layers">
            Expand All
          </button>
          <button className="small-action-btn" onClick={collapseAll} title="Collapse all layers into macro bars">
            Collapse All
          </button>
        </div>
      </div>

      {/* Layer Tiers Stack */}
      <div className="layers-stack">
        {visibleLayers.map((layer, index) => {
          const nodes = nodesByLayer.get(layer.layerId) || [];
          const isCollapsed = collapsedLayers.has(layer.layerId);

          if (nodes.length === 0 && layer.layerId === 'layer_tests') {
            return null; // Skip empty tests
          }

          return (
            <React.Fragment key={layer.layerId}>
              {/* Layer Container */}
              <section
                className={`layer-tier-card ${isCollapsed ? 'collapsed' : 'expanded'}`}
                style={{ borderLeftColor: layer.color }}
              >
                {/* Layer Header */}
                <header
                  className="layer-header"
                  onClick={() => toggleLayer(layer.layerId)}
                  title="Click to collapse / expand this layer"
                >
                  <div className="layer-title-area">
                    <span className="layer-icon">{layer.icon}</span>
                    <div className="layer-name-group">
                      <h3 className="layer-name" style={{ color: layer.color }}>
                        {layer.layerName}
                      </h3>
                      <span className="layer-desc">{layer.description}</span>
                    </div>
                  </div>

                  <div className="layer-header-controls">
                    <span className="layer-count-badge" style={{ backgroundColor: `${layer.color}22`, color: layer.color }}>
                      {nodes.length} {nodes.length === 1 ? 'item' : 'items'}
                    </span>
                    <button
                      className="layer-toggle-btn"
                      onClick={(e) => {
                        e.stopPropagation();
                        toggleLayer(layer.layerId);
                      }}
                      title={isCollapsed ? 'Expand Layer' : 'Collapse Layer'}
                      style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}
                    >
                      {isCollapsed ? <><PlusIcon size={11} /><span>Expand</span></> : <><MinusIcon size={11} /><span>Collapse</span></>}
                    </button>
                  </div>
                </header>

                {/* Layer Body */}
                {isCollapsed ? (
                  <div
                    className="layer-collapsed-summary"
                    onClick={() => toggleLayer(layer.layerId)}
                    title="Click to expand"
                  >
                    <span className="collapsed-preview-text" style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}>
                      <PackageIcon size={12} />
                      <span>
                        {nodes.length} projects condensed ({nodes.map((n) => n.name).slice(0, 4).join(', ')}
                        {nodes.length > 4 ? ` +${nodes.length - 4} more` : ''})
                      </span>
                    </span>
                    <span className="expand-hint">Click to expand ➔</span>
                  </div>
                ) : (
                  <div className="layer-nodes-grid">
                    {nodes.map((node) => {
                      const presentation = getNodePresentation(node);
                      const inCount = incomingCounts[node.id] || 0;
                      const outCount = outgoingCounts[node.id] || 0;

                      const isSelected = selectedNodeId ? (node.id === selectedNodeId || node.name === selectedNodeId) : false;

                      return (
                        <div
                          key={node.id}
                          className={`tier-project-card ${isSelected ? 'is-selected' : ''}`}
                          onClick={() => onSelectNode?.(node)}
                        >
                          <div className="tier-card-header">
                            <span
                              className="tier-node-kind"
                              style={{ color: layer.color, backgroundColor: `${layer.color}15` }}
                            >
                              {presentation.badgeLabel}
                            </span>
                            <div className="tier-io-badges">
                              {inCount > 0 && (
                                <span className="io-badge in" title={`${inCount} incoming callers`}>
                                  ← {inCount}
                                </span>
                              )}
                              {outCount > 0 && (
                                <span className="io-badge out" title={`Depends on ${outCount} items`}>
                                  {outCount} →
                                </span>
                              )}
                            </div>
                          </div>

                          <div className="tier-card-title">{node.name}</div>
                          {node.properties?.framework && (
                            <div className="tier-framework">{node.properties.framework}</div>
                          )}

                          <div className="tier-card-actions">
                            {presentation.isExecutable && (
                              <button
                                className="tier-flow-btn"
                                onClick={() => onFocusInFlow(node.name)}
                                title="Inspect in 3-column Project Flow"
                                style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}
                              >
                                <GitBranchIcon size={11} />
                                <span>Inspect Flow</span>
                              </button>
                            )}
                            {node.filePath && (
                              <button
                                className="tier-code-btn"
                                onClick={() => onOpenFile(node.filePath!, node.lineStart)}
                                title="Open project file"
                                style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}
                              >
                                <FileTextIcon size={11} />
                                <span>Code</span>
                              </button>
                            )}
                          </div>
                        </div>
                      );
                    })}
                  </div>
                )}
              </section>

              {/* Inter-Layer Dependency Arrow */}
              {index < visibleLayers.length - 1 && (
                <div className="inter-layer-connector">
                  <div className="connector-line"></div>
                  <span className="connector-arrow">▼</span>
                  <div className="connector-line"></div>
                </div>
              )}
            </React.Fragment>
          );
        })}
      </div>
    </div>
  );
};
