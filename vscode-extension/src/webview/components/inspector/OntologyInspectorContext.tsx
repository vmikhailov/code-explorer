import React, { useMemo, useState } from 'react';
import type {
  OntologyNodeSchemaDto,
  OntologyRelationshipSchemaDto,
  OntologySchemaDocumentDto,
} from '../../../../../proto/types';
import type {
  OntologyInspectorSyncedState,
  OntologyInspectorAction,
} from './inspectorContext';
import { InspectorShell, InspectorTabDef } from './InspectorShell';
import { InfoIcon, EyeIcon } from '../Icons';

const SINGLE_SPACE = ' ';

const LAYER_LABELS: Array<{ id: number; label: string }> = [
  { id: 5, label: 'Layer 5 · Logical' },
  { id: 4, label: 'Layer 4 · Semantic' },
  { id: 3, label: 'Layer 3 · Syntax' },
  { id: 2, label: 'Layer 2 · Boundaries' },
  { id: 1, label: 'Layer 1 · Physical' },
];

export interface OntologyEntityInspectorProps {
  schema: OntologySchemaDocumentDto;
  selectedNode: OntologyNodeSchemaDto;
  selectedLayerTitle?: string;
  selectedWorkspaceCount: number;
  workspaceHasNodes: boolean;
  searchQuery: string;
  showCommonProps: boolean;
  copiedCypher: boolean;
  relationshipMeta: Map<string, OntologyRelationshipSchemaDto>;
  docked?: boolean;
  onToggleCommonProps: () => void;
  onSelectKind: (kind: string) => void;
  onCopyCypher: () => void;
  onOpenNodeGrid?: (kind: string, layerTitle: string) => void;
  onRunSampleCypher?: (query: string) => void;
}

/**
 * Single reusable Ontology Entity Inspector component (DRY — shared between the
 * contextual VS Code Inspector sidebar and any embedded ontology views).
 */
export const OntologyEntityInspector: React.FC<OntologyEntityInspectorProps> = ({
  schema,
  selectedNode,
  selectedLayerTitle,
  selectedWorkspaceCount,
  workspaceHasNodes,
  searchQuery,
  showCommonProps,
  copiedCypher,
  relationshipMeta,
  docked = false,
  onToggleCommonProps,
  onSelectKind,
  onCopyCypher,
  onOpenNodeGrid,
  onRunSampleCypher,
}) => {
  const combinedOutEdges = [
    ...selectedNode.outEdges,
    ...(selectedNode.inheritedOutEdges || []),
  ];
  const combinedInEdges = [
    ...selectedNode.inEdges,
    ...(selectedNode.inheritedInEdges || []),
  ];

  return (
    <aside
      className="ontology-inspector"
      aria-label="Ontology Entity Inspector"
      style={
        docked
          ? {
              width: '100%',
              minWidth: 0,
              maxWidth: 'none',
              borderLeft: 'none',
              flex: 1,
              minHeight: 0,
            }
          : undefined
      }
    >
      <div className="ontology-inspector-head">
        <div className="ontology-inspector-badges">
          <span className={`ontology-layer-tag tag-l${selectedNode.layerId}`}>
            Layer {selectedNode.layerId}
          </span>
          {selectedNode.isAbstract && (
            <span className="ontology-abstract-badge">Abstract</span>
          )}
          <span className="ontology-inspector-plural">{selectedNode.pluralLabel}</span>
        </div>
        <div className="ontology-inspector-title-row">
          <h3 className="ontology-inspector-title">:{selectedNode.kind}</h3>
          {selectedWorkspaceCount > 0 && onOpenNodeGrid && (
            <button
              type="button"
              className="ontology-open-grid-btn"
              onClick={() =>
                onOpenNodeGrid(
                  selectedNode.kind,
                  selectedLayerTitle || `Layer ${selectedNode.layerId}`
                )
              }
              title={`Inspect ${selectedWorkspaceCount.toLocaleString()} ${selectedNode.kind} nodes in workspace`}
            >
              Browse {selectedWorkspaceCount.toLocaleString()} →
            </button>
          )}
        </div>
        {selectedNode.ancestors && selectedNode.ancestors.length > 0 && (
          <div className="ontology-lineage-row">
            <span className="ontology-lineage-label">Extends</span>
            {selectedNode.ancestors.map((anc) => (
              <button
                key={anc}
                type="button"
                className="ontology-peer-btn is-supertype"
                onClick={() => onSelectKind(anc)}
                title={`Inspect supertype :${anc}`}
              >
                :{anc}
              </button>
            ))}
          </div>
        )}
        {selectedNode.subtypes && selectedNode.subtypes.length > 0 && (
          <div className="ontology-lineage-row">
            <span className="ontology-lineage-label">Subtypes</span>
            {selectedNode.subtypes.map((sub) => (
              <button
                key={sub}
                type="button"
                className="ontology-peer-btn"
                onClick={() => onSelectKind(sub)}
                title={`Inspect subtype :${sub}`}
              >
                :{sub}
              </button>
            ))}
          </div>
        )}
        <p className="ontology-inspector-purpose">{selectedNode.purpose}</p>
        {selectedNode.idScheme && (
          <div className="ontology-urn-box">
            <span className="ontology-urn-label">URN</span>
            <code className="ontology-urn-code">{selectedNode.idScheme}</code>
          </div>
        )}
      </div>

      <div className="ontology-inspector-scroll">
        <div className="ontology-section">
          <div className="ontology-section-head">
            <span>Collected Properties ({selectedNode.properties.length})</span>
            <button
              type="button"
              className="ontology-link-btn"
              onClick={onToggleCommonProps}
            >
              {showCommonProps ? 'Hide base fields' : '+4 base fields'}
            </button>
          </div>

          {showCommonProps && (
            <div className="ontology-props-table ontology-common-props">
              {schema.commonProperties.map((cp) => (
                <div key={cp.name} className="ontology-prop-row is-common">
                  <div className="ontology-prop-key-row">
                    <code className="ontology-prop-name">{cp.name}</code>
                    <span className="ontology-prop-type">{cp.type}</span>
                  </div>
                  <div className="ontology-prop-desc">{cp.description}</div>
                </div>
              ))}
            </div>
          )}

          <div className="ontology-props-table">
            {selectedNode.properties.map((prop) => {
              const q = searchQuery.trim().toLowerCase();
              const isMatch =
                Boolean(q) &&
                (prop.name.toLowerCase().includes(q) ||
                  prop.description.toLowerCase().includes(q));
              return (
                <div
                  key={prop.name}
                  className={`ontology-prop-row ${isMatch ? 'is-highlighted' : ''}`}
                >
                  <div className="ontology-prop-key-row">
                    <code className="ontology-prop-name">{prop.name}</code>
                    <span className="ontology-prop-meta-right">
                      {prop.inheritedFrom && (
                        <span
                          className="ontology-inherited-tag"
                          title={`Inherited from :${prop.inheritedFrom}`}
                        >
                          :{prop.inheritedFrom}
                        </span>
                      )}
                      <span className="ontology-prop-type">{prop.type}</span>
                    </span>
                  </div>
                  <div className="ontology-prop-desc">{prop.description}</div>
                </div>
              );
            })}
          </div>
        </div>

        <div className="ontology-section">
          <div className="ontology-section-head">
            <span>Outbound Relationships ({combinedOutEdges.length})</span>
          </div>
          {combinedOutEdges.length === 0 ? (
            <div className="ontology-empty-note">No outbound edges declared.</div>
          ) : (
            <div className="ontology-edges-list">
              {combinedOutEdges.map((edge) => {
                const relMeta = relationshipMeta.get(edge.rel);
                const edgeProps = relMeta?.properties || [];
                return (
                  <div
                    key={`${edge.rel}->${edge.toKind}-${edge.inheritedFrom || 'own'}`}
                    className="ontology-edge-item"
                  >
                    <div className="ontology-edge-pattern">
                      <span className={`ontology-rel-chip chip-${edge.category}`}>
                        -[:{edge.rel}]-&gt;
                      </span>
                      <button
                        type="button"
                        className="ontology-peer-btn"
                        onClick={() => onSelectKind(edge.toKind)}
                        title={`Focus :${edge.toKind}`}
                      >
                        :{edge.toKind}
                      </button>
                      {edge.inheritedFrom && (
                        <span
                          className="ontology-inherited-tag"
                          title={`Inherited from :${edge.inheritedFrom}`}
                        >
                          via :{edge.inheritedFrom}
                        </span>
                      )}
                    </div>
                    {edge.description && (
                      <div className="ontology-edge-desc">{edge.description}</div>
                    )}
                    {edgeProps.length > 1 && (
                      <div className="ontology-edge-props">
                        {edgeProps.map((ep) => (
                          <code
                            key={ep.name}
                            className="ontology-edge-prop-pill"
                            title={ep.description}
                          >
                            r.{ep.name}
                          </code>
                        ))}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </div>

        <div className="ontology-section">
          <div className="ontology-section-head">
            <span>Inbound Relationships ({combinedInEdges.length})</span>
          </div>
          {combinedInEdges.length === 0 ? (
            <div className="ontology-empty-note">No inbound edges declared.</div>
          ) : (
            <div className="ontology-edges-list">
              {combinedInEdges.map((edge) => (
                <div
                  key={`${edge.fromKind}-${edge.rel}-${edge.inheritedFrom || 'own'}`}
                  className="ontology-edge-item"
                >
                  <div className="ontology-edge-pattern">
                    <button
                      type="button"
                      className="ontology-peer-btn"
                      onClick={() => onSelectKind(edge.fromKind)}
                      title={`Focus :${edge.fromKind}`}
                    >
                      :{edge.fromKind}
                    </button>
                    <span className={`ontology-rel-chip chip-${edge.category}`}>
                      -[:{edge.rel}]-&gt;
                    </span>
                    {edge.inheritedFrom && (
                      <span
                        className="ontology-inherited-tag"
                        title={`Inherited from :${edge.inheritedFrom}`}
                      >
                        via :{edge.inheritedFrom}
                      </span>
                    )}
                  </div>
                  {edge.description && (
                    <div className="ontology-edge-desc">{edge.description}</div>
                  )}
                </div>
              ))}
            </div>
          )}
        </div>

        <div className="ontology-section">
          <div className="ontology-section-head">
            <span>OpenCypher Query</span>
            <div className="ontology-cypher-actions">
              <button
                type="button"
                className="ontology-link-btn"
                onClick={onCopyCypher}
              >
                {copiedCypher ? 'Copied' : 'Copy'}
              </button>
              {onRunSampleCypher && workspaceHasNodes && (
                <button
                  type="button"
                  className="ontology-link-btn is-accent"
                  onClick={() =>
                    onRunSampleCypher(
                      selectedNode.sampleCypher.replace(/\n/g, SINGLE_SPACE)
                    )
                  }
                >
                  Load in Query Bar
                </button>
              )}
            </div>
          </div>
          <pre className="ontology-cypher-pre">
            <code>{selectedNode.sampleCypher}</code>
          </pre>
        </div>
      </div>
    </aside>
  );
};

export interface OntologyInspectorContextProps {
  state: OntologyInspectorSyncedState;
  dispatch: (action: OntologyInspectorAction) => void;
}

/**
 * Contextual Inspector renderer for `contextKind: 'ontology'`.
 */
export const OntologyInspectorContext: React.FC<OntologyInspectorContextProps> = ({
  state,
  dispatch,
}) => {
  const [activeTab, setActiveTab] = useState<'entity' | 'filters'>('entity');
  const [copiedCypher, setCopiedCypher] = useState(false);

  const relationshipMeta = useMemo(() => {
    const map = new Map<string, OntologyRelationshipSchemaDto>();
    for (const rel of state.schema.relationships || []) {
      map.set(rel.rel, rel);
    }
    return map;
  }, [state.schema.relationships]);

  const tabs: InspectorTabDef[] = [
    { id: 'entity', label: 'Entity', icon: <InfoIcon size={12} />, title: 'Selected Ontology Entity' },
    { id: 'filters', label: 'Filters', icon: <EyeIcon size={12} />, title: 'Layer & Relationship Filters' },
  ];

  const handleCopyCypher = () => {
    if (!state.selectedNode) return;
    navigator.clipboard?.writeText(state.selectedNode.sampleCypher).catch(() => {});
    setCopiedCypher(true);
    setTimeout(() => setCopiedCypher(false), 1400);
  };

  return (
    <InspectorShell
      contextTitle={state.selectedNode ? `:${state.selectedNode.kind}` : state.hudTitle}
      contextSubtitle="Ontology Browser"
      tabs={tabs}
      activeTabId={activeTab}
      onSelectTab={(id) => setActiveTab(id as 'entity' | 'filters')}
    >
      {activeTab === 'entity' && state.selectedNode && (
        <OntologyEntityInspector
          schema={state.schema}
          selectedNode={state.selectedNode}
          selectedLayerTitle={state.selectedLayerTitle}
          selectedWorkspaceCount={state.selectedWorkspaceCount}
          workspaceHasNodes={state.workspaceHasNodes}
          searchQuery={state.searchQuery}
          showCommonProps={state.showCommonProps}
          copiedCypher={copiedCypher}
          relationshipMeta={relationshipMeta}
          docked
          onToggleCommonProps={() => dispatch({ type: 'ONTOLOGY_TOGGLE_COMMON_PROPS' })}
          onSelectKind={(kind) => dispatch({ type: 'ONTOLOGY_SELECT_KIND', kind })}
          onCopyCypher={handleCopyCypher}
          onOpenNodeGrid={(kind, layerTitle) =>
            dispatch({ type: 'ONTOLOGY_OPEN_NODE_GRID', kind, layerTitle })
          }
          onRunSampleCypher={(query) =>
            dispatch({ type: 'ONTOLOGY_RUN_SAMPLE_CYPHER', query })
          }
        />
      )}

      {activeTab === 'filters' && (
        <div style={{ flex: 1, overflowY: 'auto', padding: 12, display: 'flex', flexDirection: 'column', gap: 14 }}>
          <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
            <div style={{ fontSize: 10.5, fontWeight: 700, textTransform: 'uppercase', color: '#94a3b8' }}>
              Display Mode
            </div>
            <div style={{ display: 'flex', gap: 6 }}>
              {(['graph', 'layers'] as const).map((m) => (
                <button
                  key={m}
                  type="button"
                  onClick={() => dispatch({ type: 'ONTOLOGY_SET_DISPLAY_MODE', mode: m })}
                  style={{
                    flex: 1,
                    padding: '6px 8px',
                    borderRadius: 5,
                    border: `1px solid ${state.displayMode === m ? '#38bdf8' : 'rgba(255,255,255,0.12)'}`,
                    background: state.displayMode === m ? 'rgba(56,189,248,0.16)' : 'rgba(255,255,255,0.03)',
                    color: '#e2e8f0',
                    cursor: 'pointer',
                    fontSize: 11.5,
                    fontWeight: 600,
                    textTransform: 'capitalize',
                  }}
                >
                  {m}
                </button>
              ))}
            </div>
          </div>

          <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
            <div style={{ fontSize: 10.5, fontWeight: 700, textTransform: 'uppercase', color: '#94a3b8' }}>
              Ontology Layers
            </div>
            {LAYER_LABELS.map((l) => {
              const checked = state.activeLayers.includes(l.id);
              return (
                <label
                  key={l.id}
                  style={{
                    display: 'flex',
                    alignItems: 'center',
                    gap: 8,
                    padding: '5px 8px',
                    borderRadius: 5,
                    background: 'rgba(255,255,255,0.03)',
                    cursor: 'pointer',
                    fontSize: 12,
                  }}
                >
                  <input
                    type="checkbox"
                    checked={checked}
                    onChange={() => dispatch({ type: 'ONTOLOGY_TOGGLE_LAYER', layerId: l.id })}
                  />
                  <span>{l.label}</span>
                </label>
              );
            })}
          </div>

          <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
            <div style={{ fontSize: 10.5, fontWeight: 700, textTransform: 'uppercase', color: '#94a3b8' }}>
              Relationship Categories
            </div>
            {(state.schema.edgeCategories || []).map((cat) => {
              const checked = state.activeCategories.includes(cat.id);
              return (
                <label
                  key={cat.id}
                  style={{
                    display: 'flex',
                    alignItems: 'center',
                    gap: 8,
                    padding: '5px 8px',
                    borderRadius: 5,
                    background: 'rgba(255,255,255,0.03)',
                    cursor: 'pointer',
                    fontSize: 12,
                  }}
                >
                  <input
                    type="checkbox"
                    checked={checked}
                    onChange={() => dispatch({ type: 'ONTOLOGY_TOGGLE_CATEGORY', category: cat.id })}
                  />
                  <span>{cat.label}</span>
                </label>
              );
            })}
          </div>

          {state.workspaceHasNodes && (
            <label
              style={{
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'space-between',
                gap: 8,
                padding: '7px 8px',
                borderRadius: 6,
                border: '1px solid rgba(255,255,255,0.1)',
                background: 'rgba(255,255,255,0.03)',
                cursor: 'pointer',
                fontSize: 12,
              }}
            >
              <span style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                <input
                  type="checkbox"
                  checked={state.onlyActiveInWorkspace}
                  onChange={() => dispatch({ type: 'ONTOLOGY_TOGGLE_ACTIVE_ONLY' })}
                />
                <span>Active in Workspace</span>
              </span>
              <span style={{ fontSize: 11, fontFamily: 'monospace', color: '#38bdf8' }}>
                {state.activeWorkspaceKindsCount}/{state.schema.nodes.length}
              </span>
            </label>
          )}
        </div>
      )}
    </InspectorShell>
  );
};
