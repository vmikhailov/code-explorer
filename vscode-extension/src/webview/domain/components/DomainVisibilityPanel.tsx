import React, { useState, useMemo, useCallback, useEffect } from 'react';
import {
  SelectedNodeDetail,
  EntityKind,
  CustomNodeGroup,
  CustomNodeGroupInput,
  SmartGroupKey,
  SmartGroupRule,
} from '../types';
import { FloatingPanel } from '../../components/FloatingPanel';
import { EyeIcon, GroupGridIcon, RotateCcwIcon, XIcon, SettingsIcon, ZapIcon, LayersIcon } from '../../components/Icons';
import { EntityNodeBadge, getEntityBadgeMeta } from '../entityBadges';
import { matchesSearchPattern } from '../searchUtils';
import {
  SmartEdgeLike,
  computeSmartPartitions,
  getAvailableSmartKeys,
  getSmartGroupKeyMeta,
  resolveGroupMemberIds,
} from '../smartGrouping';

export interface HiddenItem {
  id: string;
  label: string;
  kind: string;
  kindTag: string;
  badgeColor: string;
  reasonTag: string;
}

export interface DomainVisibilityPanelProps {
  nodeDetailMap: Map<string, SelectedNodeDetail>;
  rawEdges?: SmartEdgeLike[];
  echelonMap?: Map<string, number>;
  hiddenNodeIds?: Set<string>;
  hiddenTypes?: Set<EntityKind>;
  hiddenOrbitTiers?: Set<number>;
  hideSingleConnectionDbs?: boolean;
  muteFoundationLibEdges?: boolean;
  hidePrivateLibs?: boolean;
  hideFoundationLibs?: boolean;
  hideIsolatedNodes?: boolean;
  showTransitiveEdges?: boolean;
  groupedTypes?: Set<EntityKind>;
  onToggleTypeGrouping?: (kind: EntityKind) => void;
  customGroups?: CustomNodeGroup[];
  onCreateCustomGroup?: (name: string, nodeIds: string[], rule?: SmartGroupRule) => void;
  onCreateCustomGroups?: (groups: CustomNodeGroupInput[]) => void;
  onToggleCustomGroupCollapse?: (groupId: string) => void;
  onDeleteCustomGroup?: (groupId: string) => void;
  onDeleteCustomGroupBatch?: (batchId: string) => void;
  onSelectGroupNode?: (groupId: string) => void;
  counts?: {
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
  onUnhideNode?: (id: string) => void;
  onRestoreAll?: () => void;
  onToggleType?: (kind: EntityKind) => void;
  onToggleSingleConnectionDbs?: () => void;
  onToggleMuteFoundationLibEdges?: () => void;
  onTogglePrivateLibs?: () => void;
  onToggleFoundationLibs?: () => void;
  onToggleIsolatedNodes?: () => void;
  onToggleTransitiveEdges?: () => void;
  isCollapsed?: boolean;
  onToggleCollapse?: (collapsed: boolean) => void;
  docked?: boolean;
  onClose?: () => void;
  appearanceSection?: React.ReactNode;
  hasCustomAppearance?: boolean;
  customPresetsSlot?: React.ReactNode;
}

export interface EntityTypeItem {
  kind: EntityKind;
  label: string;
  icon: string;
  color: string;
  count: number;
}

export function isClientSynthesizedGroupId(id: string): boolean {
  return id.startsWith('group:kind:') || id.startsWith('group:custom:');
}

/**
 * Derives the visible entity type summary cards from `nodeDetailMap`.
 * - Skips client-synthesized group nodes (`group:kind:*` / `group:custom:*`) so underlying raw
 *   members are not double-counted.
 * - Counts server-grouped category nodes (`properties.is_group === 'true'`) by their `member_count`
 *   and server cluster nodes (`isGroup` without `group:` prefix) as 1 visible cluster node,
 *   so every ontological entity type visible on the canvas (including `CliTool`, `Worker`, etc.)
 *   appears in the Inspector and can be hidden or grouped.
 * - Keeps active `groupedTypes` entries visible even if server-side collapsing removed raw members.
 */
export function deriveVisibilityEntityTypes(
  nodeDetailMap: Map<string, SelectedNodeDetail>,
  groupedTypes?: Set<EntityKind>
): EntityTypeItem[] {
  const countsByKind = new Map<EntityKind, number>();
  for (const [id, node] of nodeDetailMap.entries()) {
    if (isClientSynthesizedGroupId(id)) continue;
    if (node.isGroup) {
      if (node.properties?.is_group === 'true') {
        const mc = parseInt(node.properties.member_count || '1', 10);
        const weight = Number.isFinite(mc) && mc > 0 ? mc : 1;
        countsByKind.set(node.kind, (countsByKind.get(node.kind) ?? 0) + weight);
      } else {
        countsByKind.set(node.kind, (countsByKind.get(node.kind) ?? 0) + 1);
      }
      continue;
    }
    countsByKind.set(node.kind, (countsByKind.get(node.kind) ?? 0) + 1);
  }
  if (groupedTypes) {
    for (const kind of groupedTypes) {
      if (!countsByKind.has(kind)) {
        countsByKind.set(kind, 0);
      }
    }
  }
  return Array.from(countsByKind.entries())
    .map(([kind, count]) => {
      const meta = getEntityBadgeMeta(kind);
      return {
        kind,
        label: meta.label,
        icon: meta.code,
        color: meta.bgColor,
        count,
      };
    })
    .sort((a, b) => b.count - a.count || a.label.localeCompare(b.label));
}

export const DomainVisibilityPanel: React.FC<DomainVisibilityPanelProps> = (props) => {
  const hiddenNodeIds = props.hiddenNodeIds || new Set<string>();
  const hiddenTypes = props.hiddenTypes || new Set<EntityKind>();
  const hiddenOrbitTiers = props.hiddenOrbitTiers || new Set<number>();
  const hideSingleConnectionDbs = !!props.hideSingleConnectionDbs;
  const muteFoundationLibEdges = props.muteFoundationLibEdges !== false;
  const hidePrivateLibs = !!props.hidePrivateLibs;
  const hideFoundationLibs = !!props.hideFoundationLibs;
  const hideIsolatedNodes = !!props.hideIsolatedNodes;
  const showTransitiveEdges = !!props.showTransitiveEdges;
  const unhideNode = props.onUnhideNode;
  const restoreAllHiddenNodes = props.onRestoreAll;
  const isHiddenPanelCollapsed = !!props.isCollapsed;
  const setIsHiddenPanelCollapsed = props.onToggleCollapse;
  const toggleType = props.onToggleType;
  const toggleSingleConnDbs = props.onToggleSingleConnectionDbs;
  const toggleMuteFoundationLibs = props.onToggleMuteFoundationLibEdges;
  const togglePrivateLibs = props.onTogglePrivateLibs;
  const toggleFoundationLibs = props.onToggleFoundationLibs;
  const toggleIsolated = props.onToggleIsolatedNodes;
  const toggleTransitive = props.onToggleTransitiveEdges;
  const nodeDetailMap = props.nodeDetailMap;

  const groupedTypes: Set<EntityKind> = props.groupedTypes || new Set<EntityKind>();
  const toggleTypeGrouping = props.onToggleTypeGrouping;
  const customGroups: CustomNodeGroup[] = props.customGroups || [];
  const createCustomGroup = props.onCreateCustomGroup;
  const createCustomGroups = props.onCreateCustomGroups;
  const toggleCustomGroupCollapse = props.onToggleCustomGroupCollapse;
  const deleteCustomGroup = props.onDeleteCustomGroup;
  const deleteCustomGroupBatch = props.onDeleteCustomGroupBatch;
  const onSelectGroupNode = props.onSelectGroupNode;
  const rawEdges: SmartEdgeLike[] = props.rawEdges || [];

  const [isSettingsOpen, setIsSettingsOpen] = useState(false);
  const [isCreatingGroup, setIsCreatingGroup] = useState(false);
  const [isSmartGrouping, setIsSmartGrouping] = useState(false);
  const [newGroupName, setNewGroupName] = useState('');
  const [groupEntitySearch, setGroupEntitySearch] = useState('');
  const [saveAsDynamicRule, setSaveAsDynamicRule] = useState(false);
  const [groupSelectedNodeIds, setGroupSelectedNodeIds] = useState<Set<string>>(new Set());

  // Smart Group builder state
  const [smartScopeKind, setSmartScopeKind] = useState<EntityKind | 'ALL'>('ALL');
  const [smartKey, setSmartKey] = useState<SmartGroupKey>('prefix');
  const [smartDepth, setSmartDepth] = useState<number>(2);
  const [smartSelectedBuckets, setSmartSelectedBuckets] = useState<Set<string>>(new Set());

  // All visible raw nodes eligible for smart grouping & live rule evaluation
  const visibleRawNodes = useMemo(() => {
    const list: SelectedNodeDetail[] = [];
    for (const [id, node] of nodeDetailMap.entries()) {
      if (isClientSynthesizedGroupId(id)) continue;
      if (hiddenNodeIds.has(id)) continue;
      if (hiddenTypes.has(node.kind)) continue;
      if (node.isGroup) continue;
      list.push(node);
    }
    return list;
  }, [nodeDetailMap, hiddenNodeIds, hiddenTypes]);

  const smartScopeKinds = useMemo(
    () => (smartScopeKind === 'ALL' ? undefined : [smartScopeKind]),
    [smartScopeKind]
  );

  const smartScopeOptions = useMemo(() => {
    const counts = new Map<EntityKind, number>();
    for (const n of visibleRawNodes) {
      counts.set(n.kind, (counts.get(n.kind) ?? 0) + 1);
    }
    return Array.from(counts.entries())
      .filter(([, c]) => c >= 2)
      .map(([kind, count]) => ({
        kind,
        label: getEntityBadgeMeta(kind).label,
        count,
      }))
      .sort((a, b) => b.count - a.count || a.label.localeCompare(b.label));
  }, [visibleRawNodes]);

  const availableSmartKeys = useMemo(
    () =>
      isSmartGrouping
        ? getAvailableSmartKeys(visibleRawNodes, rawEdges, smartScopeKinds, props.echelonMap)
        : [],
    [isSmartGrouping, visibleRawNodes, rawEdges, smartScopeKinds, props.echelonMap]
  );

  // Auto-select the first productive key (and its recommended depth) when opening or changing scope
  useEffect(() => {
    if (!isSmartGrouping || availableSmartKeys.length === 0) return;
    const currentOpt = availableSmartKeys.find((k) => k.key === smartKey);
    if (!currentOpt || currentOpt.bucketCount === 0) {
      const firstUseful = availableSmartKeys.find((k) => k.bucketCount > 0);
      if (firstUseful) {
        setSmartKey(firstUseful.key);
        setSmartDepth(firstUseful.recommendedDepth);
      }
    }
  }, [isSmartGrouping, availableSmartKeys, smartKey]);

  const smartBuckets = useMemo(() => {
    if (!isSmartGrouping) return [];
    return computeSmartPartitions(visibleRawNodes, rawEdges, {
      scopeKinds: smartScopeKinds,
      key: smartKey,
      depth: smartDepth,
      minSize: 2,
      echelonMap: props.echelonMap,
    });
  }, [isSmartGrouping, visibleRawNodes, rawEdges, smartScopeKinds, smartKey, smartDepth, props.echelonMap]);

  // Select all preview buckets by default whenever buckets change
  useEffect(() => {
    setSmartSelectedBuckets(new Set(smartBuckets.map((b) => b.keyValue)));
  }, [smartBuckets]);

  const handleApplySmartGroups = useCallback(() => {
    const chosen = smartBuckets.filter((b) => smartSelectedBuckets.has(b.keyValue));
    if (chosen.length === 0) return;

    const meta = getSmartGroupKeyMeta(smartKey);
    const depthSuffix = meta.supportsDepth ? ` ·${smartDepth}` : '';
    const scopeSuffix =
      smartScopeKind === 'ALL' ? '' : ` · ${getEntityBadgeMeta(smartScopeKind).label}s`;
    const batchId = `sb_${Date.now().toString(36)}_${Math.random().toString(36).substring(2, 6)}`;
    const batchLabel = `By ${meta.shortLabel}${depthSuffix}${scopeSuffix}`;

    const inputs: CustomNodeGroupInput[] = chosen.map((b) => ({
      name: b.label,
      nodeIds: b.nodeIds,
      rule: {
        scopeKinds: smartScopeKinds,
        key: smartKey,
        keyValue: b.keyValue,
        ...(meta.supportsDepth ? { depth: smartDepth } : {}),
      },
      batchId,
      batchLabel,
    }));

    if (createCustomGroups) {
      createCustomGroups(inputs);
    } else if (createCustomGroup) {
      for (const item of inputs) {
        createCustomGroup(item.name, item.nodeIds, item.rule);
      }
    }
    setIsSmartGrouping(false);
  }, [
    smartBuckets,
    smartSelectedBuckets,
    smartKey,
    smartDepth,
    smartScopeKind,
    smartScopeKinds,
    createCustomGroups,
    createCustomGroup,
  ]);

  const availableNodesForGroup = useMemo(() => {
    const list: SelectedNodeDetail[] = [];
    const q = groupEntitySearch.trim();
    for (const node of visibleRawNodes) {
      if (q) {
        const fields = [
          node.displayName,
          node.name,
          node.kind,
          node.displayTag,
          node.language,
          node.framework,
          node.domain,
          node.primaryFilePath,
          node.id,
        ];
        if (!matchesSearchPattern(fields, q)) continue;
      }
      list.push(node);
    }
    list.sort((a, b) => (a.displayName || a.name).localeCompare(b.displayName || b.name));
    return list;
  }, [visibleRawNodes, groupEntitySearch]);

  const areAllMatchingSelected = useMemo(() => {
    if (availableNodesForGroup.length === 0) return false;
    return availableNodesForGroup.every((node) => groupSelectedNodeIds.has(node.id));
  }, [availableNodesForGroup, groupSelectedNodeIds]);

  const handleToggleSelectAllMatching = useCallback(() => {
    setGroupSelectedNodeIds((prev) => {
      const next = new Set(prev);
      if (areAllMatchingSelected) {
        for (const node of availableNodesForGroup) {
          next.delete(node.id);
        }
      } else {
        for (const node of availableNodesForGroup) {
          next.add(node.id);
        }
      }
      return next;
    });
  }, [areAllMatchingSelected, availableNodesForGroup]);

  const handleCreateGroupSubmit = (e?: React.FormEvent) => {
    if (e) e.preventDefault();
    const q = groupEntitySearch.trim();
    const useRule = saveAsDynamicRule && q.length > 0;
    const effectiveIds = useRule
      ? availableNodesForGroup.map((n) => n.id)
      : Array.from(groupSelectedNodeIds);
    if (effectiveIds.length === 0 || !createCustomGroup) return;
    const name = newGroupName.trim() || (useRule ? q : `Group (${effectiveIds.length})`);
    createCustomGroup(name, effectiveIds, useRule ? { query: q } : undefined);
    setNewGroupName('');
    setGroupEntitySearch('');
    setSaveAsDynamicRule(false);
    setGroupSelectedNodeIds(new Set());
    setIsCreatingGroup(false);
  };

  // Resolve live member counts for custom/smart groups so dynamic rules display accurate counts
  const resolvedGroupCounts = useMemo(() => {
    const map = new Map<string, number>();
    for (const g of customGroups) {
      if (g.rule) {
        map.set(
          g.id,
          resolveGroupMemberIds(g, visibleRawNodes, rawEdges, props.echelonMap).length
        );
      } else {
        map.set(g.id, g.nodeIds.length);
      }
    }
    return map;
  }, [customGroups, visibleRawNodes, rawEdges, props.echelonMap]);

  // Organize customGroups into smart batches and standalone manual/rule groups
  const { smartBatches, standaloneCustomGroups } = useMemo(() => {
    const batchOrder: string[] = [];
    const batchMap = new Map<string, { batchId: string; label: string; groups: CustomNodeGroup[] }>();
    const standalone: CustomNodeGroup[] = [];
    for (const g of customGroups) {
      if (g.batchId) {
        let entry = batchMap.get(g.batchId);
        if (!entry) {
          entry = {
            batchId: g.batchId,
            label: g.batchLabel || 'Smart Group',
            groups: [],
          };
          batchMap.set(g.batchId, entry);
          batchOrder.push(g.batchId);
        }
        entry.groups.push(g);
      } else {
        standalone.push(g);
      }
    }
    return {
      smartBatches: batchOrder.map((id) => batchMap.get(id)!),
      standaloneCustomGroups: standalone,
    };
  }, [customGroups]);

  const [hiddenSearchQuery, setHiddenSearchQuery] = useState('');

  const hasCustomPresets = Boolean(props.customPresetsSlot);

  // Derive entity types directly from the ontological node kinds present in the graph (including server clusters & server-grouped categories)
  const entityTypes: EntityTypeItem[] = useMemo(
    () => deriveVisibilityEntityTypes(nodeDetailMap, groupedTypes),
    [nodeDetailMap, groupedTypes]
  );

  const entityTypeCounts = useMemo(
    () => ({
      singleConnDbs: props.counts?.singleConnDbs ?? 0,
      sharedDbs: props.counts?.sharedDbs ?? 0,
      foundationLibs: props.counts?.foundationLibs ?? 0,
      foundationLibThreshold: props.counts?.foundationLibThreshold ?? 4,
      privateLibs: props.counts?.privateLibs ?? 0,
      sharedLibs: props.counts?.sharedLibs ?? 0,
      transitiveCalls: props.counts?.transitiveCalls ?? 0,
    }),
    [props.counts]
  );

  // Collect all effectively hidden items with reasons
  const allHiddenItems = useMemo(() => {
    const items: HiddenItem[] = [];

    for (const [id, node] of nodeDetailMap.entries()) {
      if (isClientSynthesizedGroupId(id)) continue;
      let isHidden = false;
      let reason = 'Manual';

      if (hiddenNodeIds.has(id)) {
        isHidden = true;
        reason = 'Manual';
      } else if (hiddenTypes.has(node.kind)) {
        isHidden = true;
        reason = `${node.kind} Filter`;
      } else if (node.tier !== undefined && hiddenOrbitTiers.has(node.tier)) {
        isHidden = true;
        reason = `Tier ${node.tier + 1} Filter`;
      } else if (hideSingleConnectionDbs && node.kind === 'Database' && node.inboundCallsCount <= 1) {
        isHidden = true;
        reason = 'Single-Connection DB';
      } else if (
        hideIsolatedNodes &&
        node.inboundCallsCount === 0 &&
        node.outboundCallsCount === 0 &&
        node.dbCount === 0 &&
        node.messagingCount === 0
      ) {
        isHidden = true;
        reason = 'Isolated Node';
      }

      if (isHidden) {
        items.push({
          id,
          label: node.displayName || node.name,
          kind: node.kind,
          kindTag: node.displayTag || node.kind.substring(0, 3).toUpperCase(),
          badgeColor: node.bgColor || '#64748b',
          reasonTag: reason,
        });
      }
    }

    return items;
  }, [
    nodeDetailMap,
    hiddenNodeIds,
    hiddenTypes,
    hiddenOrbitTiers,
    hideSingleConnectionDbs,
    hideIsolatedNodes,
  ]);

  const filteredHiddenItems = useMemo(() => {
    if (!hiddenSearchQuery.trim()) return allHiddenItems;
    const q = hiddenSearchQuery.toLowerCase().trim();
    return allHiddenItems.filter(
      (item) =>
        item.label.toLowerCase().includes(q) ||
        item.kind.toLowerCase().includes(q) ||
        item.reasonTag.toLowerCase().includes(q)
    );
  }, [allHiddenItems, hiddenSearchQuery]);

  const handleToggleKind = (kind: EntityKind) => {
    if (toggleType) {
      toggleType(kind);
    }
  };

  const hasAnyFiltersOrHidden =
    allHiddenItems.length > 0 ||
    hiddenTypes.size > 0 ||
    groupedTypes.size > 0 ||
    customGroups.length > 0 ||
    hideSingleConnectionDbs ||
    hideIsolatedNodes;

  const content = (
    <div style={{ display: 'flex', flexDirection: 'column', flex: 1, minHeight: 0, overflow: 'hidden' }}>
      {isSettingsOpen && props.appearanceSection && (
        <div className="panel-settings-drawer">
          <div className="panel-settings-drawer-header">
            <span className="panel-settings-drawer-title">
              <SettingsIcon size={11} />
              <span>Node &amp; Edge Appearance</span>
            </span>
            <button
              type="button"
              className="floating-dock-btn close-btn"
              style={{ width: 20, height: 20, minWidth: 20, padding: 0 }}
              onClick={() => setIsSettingsOpen(false)}
              title="Close appearance settings"
            >
              <XIcon size={11} />
            </button>
          </div>
          {props.appearanceSection}
        </div>
      )}
      <div className="domain-visibility-panel-body" style={{ display: 'flex', flexDirection: 'column', gap: '14px', padding: '10px 12px', flex: 1, minHeight: 0, overflowY: 'auto' }}>
      {/* 1. Quick Entity Type Toggles */}
      <div className="visibility-section">
        <div className="visibility-section-header">
          <span className="visibility-section-title">Entity Types</span>
          <span className="visibility-section-hint">Click card to hide; click ⊞ to group into 1 node</span>
        </div>
        <div className="visibility-type-grid">
          {entityTypes.map((item) => {
            const isHidden = hiddenTypes.has(item.kind);
            const isGrouped = groupedTypes.has(item.kind);
            return (
              <div
                key={item.kind}
                role="button"
                tabIndex={0}
                className={`visibility-type-card ${isHidden ? 'is-hidden' : 'is-visible'}${isGrouped && !isHidden ? ' is-grouped' : ''}`}
                onClick={() => handleToggleKind(item.kind)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' || e.key === ' ') {
                    handleToggleKind(item.kind);
                  }
                }}
                title={isHidden ? `Show ${item.label}` : `Hide ${item.label}`}
              >
                <div className="visibility-type-left">
                  <EntityNodeBadge kind={item.kind} size={24} isGroup={isGrouped} />
                  <span className="visibility-type-name">{item.label}</span>
                </div>
                <div className="visibility-type-right">
                  <span
                    className="visibility-type-count"
                    style={{
                      backgroundColor: isHidden
                        ? 'rgba(239, 68, 68, 0.2)'
                        : isGrouped
                          ? 'rgba(56, 189, 248, 0.25)'
                          : 'rgba(255, 255, 255, 0.08)',
                      color: isGrouped && !isHidden ? '#bae6fd' : undefined,
                    }}
                  >
                    {item.count}
                  </span>
                  {toggleTypeGrouping && (
                    <span
                      role="button"
                      tabIndex={0}
                      aria-pressed={isGrouped}
                      className={`visibility-type-group-btn ${isGrouped ? 'is-active' : ''}`}
                      onClick={(e) => {
                        e.stopPropagation();
                        toggleTypeGrouping(item.kind);
                      }}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter' || e.key === ' ') {
                          e.stopPropagation();
                          toggleTypeGrouping(item.kind);
                        }
                      }}
                      title={
                        isGrouped
                          ? `Grouped — click to ungroup ${item.label} (show individual nodes)`
                          : `Not grouped — click to group all ${item.label} into 1 summary node`
                      }
                    >
                      <GroupGridIcon size={13} />
                    </span>
                  )}
                  <span className="visibility-type-eye">
                    <EyeIcon size={13} />
                  </span>
                </div>
              </div>
            );
          })}
        </div>
      </div>

      {/* 2. Node Groups */}
      <div className="visibility-section">
        <div className="visibility-section-header" style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6 }}>
          <div>
            <span className="visibility-section-title">Node Groups</span>
            <span className="visibility-section-hint">Group by key, live rule, or manual selection</span>
          </div>
          <div style={{ display: 'flex', alignItems: 'center', gap: 4, flexShrink: 0 }}>
            <button
              type="button"
              className="visibility-smart-group-btn"
              onClick={() => {
                setIsSmartGrouping((prev) => {
                  const next = !prev;
                  if (next) setIsCreatingGroup(false);
                  return next;
                });
              }}
              style={{
                background: isSmartGrouping ? 'rgba(139, 92, 246, 0.25)' : 'rgba(139, 92, 246, 0.12)',
                border: `1px solid ${isSmartGrouping ? 'rgba(167, 139, 250, 0.65)' : 'rgba(167, 139, 250, 0.32)'}`,
                borderRadius: 4,
                color: isSmartGrouping ? '#ddd6fe' : '#c4b5fd',
                padding: '2px 7px',
                fontSize: '10.5px',
                fontWeight: 600,
                cursor: 'pointer',
              }}
              title="Automatically group nodes by prefix, folder, engine, language, domain, connectivity, or identical neighbors"
            >
              {isSmartGrouping ? 'Close' : <span style={{ display: 'inline-flex', alignItems: 'center', gap: 3 }}><ZapIcon size={11} /><span>Smart</span></span>}
            </button>
            <button
              type="button"
              className="visibility-new-group-btn"
              onClick={() => {
                setIsCreatingGroup((prev) => {
                  const next = !prev;
                  if (next) setIsSmartGrouping(false);
                  return next;
                });
              }}
              style={{
                background: isCreatingGroup ? 'rgba(56, 189, 248, 0.2)' : 'rgba(255, 255, 255, 0.06)',
                border: `1px solid ${isCreatingGroup ? 'rgba(56, 189, 248, 0.5)' : 'rgba(255, 255, 255, 0.12)'}`,
                borderRadius: 4,
                color: isCreatingGroup ? '#38bdf8' : '#cbd5e1',
                padding: '2px 7px',
                fontSize: '10.5px',
                fontWeight: 600,
                cursor: 'pointer',
              }}
            >
              {isCreatingGroup ? 'Cancel' : '+ Manual'}
            </button>
          </div>
        </div>

        {/* Smart Group Drawer (Scope + Key + Live Preview) */}
        {isSmartGrouping && (
          <div
            style={{
              marginTop: 6,
              padding: '8px',
              background: 'rgba(15, 23, 42, 0.55)',
              border: '1px solid rgba(167, 139, 250, 0.35)',
              borderRadius: 6,
              display: 'flex',
              flexDirection: 'column',
              gap: 8,
            }}
          >
            {/* Scope chips */}
            <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
              <span style={{ fontSize: '9.5px', fontWeight: 600, textTransform: 'uppercase', letterSpacing: '0.04em', color: '#94a3b8' }}>
                Scope
              </span>
              <div style={{ display: 'flex', flexWrap: 'wrap', gap: 4 }}>
                <button
                  type="button"
                  onClick={() => setSmartScopeKind('ALL')}
                  style={{
                    background: smartScopeKind === 'ALL' ? 'rgba(139, 92, 246, 0.3)' : 'rgba(255, 255, 255, 0.05)',
                    border: `1px solid ${smartScopeKind === 'ALL' ? 'rgba(167, 139, 250, 0.6)' : 'rgba(255, 255, 255, 0.1)'}`,
                    borderRadius: 4,
                    color: smartScopeKind === 'ALL' ? '#ede9fe' : '#cbd5e1',
                    fontSize: '10px',
                    fontWeight: 600,
                    padding: '2px 6px',
                    cursor: 'pointer',
                  }}
                >
                  All ({visibleRawNodes.length})
                </button>
                {smartScopeOptions.map((opt) => {
                  const active = smartScopeKind === opt.kind;
                  return (
                    <button
                      key={opt.kind}
                      type="button"
                      onClick={() => setSmartScopeKind(opt.kind)}
                      style={{
                        background: active ? 'rgba(139, 92, 246, 0.3)' : 'rgba(255, 255, 255, 0.05)',
                        border: `1px solid ${active ? 'rgba(167, 139, 250, 0.6)' : 'rgba(255, 255, 255, 0.1)'}`,
                        borderRadius: 4,
                        color: active ? '#ede9fe' : '#cbd5e1',
                        fontSize: '10px',
                        fontWeight: 600,
                        padding: '2px 6px',
                        cursor: 'pointer',
                      }}
                    >
                      {opt.label} ({opt.count})
                    </button>
                  );
                })}
              </div>
            </div>

            {/* Key selector + optional depth control */}
            <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6 }}>
                <span style={{ fontSize: '9.5px', fontWeight: 600, textTransform: 'uppercase', letterSpacing: '0.04em', color: '#94a3b8' }}>
                  Group by
                </span>
                {getSmartGroupKeyMeta(smartKey).supportsDepth && (
                  <div style={{ display: 'flex', alignItems: 'center', gap: 3 }}>
                    <span style={{ fontSize: '9.5px', color: '#94a3b8' }}>Depth</span>
                    {Array.from(
                      { length: getSmartGroupKeyMeta(smartKey).maxDepth ?? 2 },
                      (_, i) => i + 1
                    ).map((d) => (
                      <button
                        key={d}
                        type="button"
                        onClick={() => setSmartDepth(d)}
                        style={{
                          background: smartDepth === d ? 'rgba(139, 92, 246, 0.35)' : 'rgba(255, 255, 255, 0.06)',
                          border: `1px solid ${smartDepth === d ? 'rgba(167, 139, 250, 0.65)' : 'rgba(255, 255, 255, 0.12)'}`,
                          borderRadius: 3,
                          color: smartDepth === d ? '#f5f3ff' : '#94a3b8',
                          fontSize: '10px',
                          fontWeight: 600,
                          width: 20,
                          height: 18,
                          padding: 0,
                          cursor: 'pointer',
                        }}
                      >
                        {d}
                      </button>
                    ))}
                  </div>
                )}
              </div>
              <select
                value={smartKey}
                onChange={(e) => {
                  const nextKey = e.target.value as SmartGroupKey;
                  setSmartKey(nextKey);
                  const found = availableSmartKeys.find((k) => k.key === nextKey);
                  if (found) setSmartDepth(found.recommendedDepth);
                }}
                style={{
                  width: '100%',
                  boxSizing: 'border-box',
                  background: '#0f172a',
                  border: '1px solid rgba(255, 255, 255, 0.16)',
                  borderRadius: 4,
                  padding: '4px 6px',
                  fontSize: '11px',
                  color: '#f1f5f9',
                  outline: 'none',
                }}
              >
                {availableSmartKeys
                  .slice()
                  .sort((a, b) => (b.bucketCount > 0 ? 1 : 0) - (a.bucketCount > 0 ? 1 : 0))
                  .map((opt) => (
                    <option key={opt.key} value={opt.key} disabled={opt.bucketCount === 0}>
                      {opt.label} — {opt.bucketCount > 0 ? `${opt.bucketCount} ${opt.bucketCount === 1 ? 'group' : 'groups'} (${opt.matchedNodeCount})` : 'no groups'}
                    </option>
                  ))}
              </select>
              <span style={{ fontSize: '9.5px', color: '#64748b', lineHeight: 1.3 }}>
                {getSmartGroupKeyMeta(smartKey).description}
              </span>
            </div>

            {/* Live bucket preview */}
            {smartBuckets.length > 0 ? (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between' }}>
                  <span style={{ fontSize: '9.5px', color: '#94a3b8' }}>
                    Preview ({smartSelectedBuckets.size}/{smartBuckets.length} selected)
                  </span>
                  <button
                    type="button"
                    onClick={() => {
                      if (smartSelectedBuckets.size === smartBuckets.length) {
                        setSmartSelectedBuckets(new Set());
                      } else {
                        setSmartSelectedBuckets(new Set(smartBuckets.map((b) => b.keyValue)));
                      }
                    }}
                    style={{
                      background: 'none',
                      border: 'none',
                      color: '#a78bfa',
                      fontSize: '10px',
                      cursor: 'pointer',
                      padding: 0,
                    }}
                  >
                    {smartSelectedBuckets.size === smartBuckets.length ? 'Deselect All' : 'Select All'}
                  </button>
                </div>
                <div
                  style={{
                    maxHeight: 156,
                    overflowY: 'auto',
                    display: 'flex',
                    flexDirection: 'column',
                    gap: 3,
                  }}
                >
                  {smartBuckets.map((bucket) => {
                    const checked = smartSelectedBuckets.has(bucket.keyValue);
                    return (
                      <label
                        key={bucket.keyValue}
                        style={{
                          display: 'flex',
                          alignItems: 'flex-start',
                          gap: 6,
                          padding: '4px 5px',
                          borderRadius: 4,
                          background: checked ? 'rgba(139, 92, 246, 0.14)' : 'rgba(255, 255, 255, 0.02)',
                          border: `1px solid ${checked ? 'rgba(167, 139, 250, 0.3)' : 'transparent'}`,
                          cursor: 'pointer',
                        }}
                      >
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={() => {
                            setSmartSelectedBuckets((prev) => {
                              const next = new Set(prev);
                              if (next.has(bucket.keyValue)) next.delete(bucket.keyValue);
                              else next.add(bucket.keyValue);
                              return next;
                            });
                          }}
                          style={{ marginTop: 2, cursor: 'pointer' }}
                        />
                        <EntityNodeBadge kind={bucket.dominantKind || 'Group'} size={18} isGroup />
                        <div style={{ minWidth: 0, flex: 1 }}>
                          <div style={{ display: 'flex', alignItems: 'center', gap: 5 }}>
                            <span style={{ fontSize: '11px', fontWeight: 600, color: '#f1f5f9', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                              {bucket.label}
                            </span>
                            <span style={{ fontSize: '9.5px', color: '#c4b5fd', flexShrink: 0 }}>
                              ({bucket.nodeIds.length})
                            </span>
                          </div>
                          <div style={{ fontSize: '9.5px', color: '#64748b', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                            {bucket.sampleNames.join(', ')}
                            {bucket.nodeIds.length > bucket.sampleNames.length ? ', …' : ''}
                          </div>
                        </div>
                      </label>
                    );
                  })}
                </div>
                <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 6, paddingTop: 2 }}>
                  <button
                    type="button"
                    onClick={() => setIsSmartGrouping(false)}
                    style={{
                      background: 'none',
                      border: 'none',
                      color: '#94a3b8',
                      fontSize: '11px',
                      cursor: 'pointer',
                      padding: '3px 8px',
                    }}
                  >
                    Cancel
                  </button>
                  <button
                    type="button"
                    disabled={smartSelectedBuckets.size === 0}
                    onClick={handleApplySmartGroups}
                    style={{
                      background: smartSelectedBuckets.size > 0 ? '#7c3aed' : 'rgba(255, 255, 255, 0.08)',
                      color: smartSelectedBuckets.size > 0 ? '#ffffff' : '#64748b',
                      border: 'none',
                      borderRadius: 4,
                      padding: '3px 10px',
                      fontSize: '11px',
                      fontWeight: 600,
                      cursor: smartSelectedBuckets.size > 0 ? 'pointer' : 'default',
                    }}
                  >
                    Apply ({smartSelectedBuckets.size} {smartSelectedBuckets.size === 1 ? 'group' : 'groups'})
                  </button>
                </div>
              </div>
            ) : (
              <div style={{ fontSize: '10.5px', color: '#64748b', fontStyle: 'italic', padding: '2px 0' }}>
                No groups of ≥ 2 entities for this key &amp; scope. Try another key, depth, or scope.
              </div>
            )}
          </div>
        )}

        {/* Active Groups List */}
        <div className="visibility-groups-list" style={{ display: 'flex', flexDirection: 'column', gap: 6, marginTop: 4 }}>
          {/* Active Category Groups */}
          {Array.from(groupedTypes).map((kind) => {
            let count = 0;
            for (const [id, n] of nodeDetailMap.entries()) {
              if (isClientSynthesizedGroupId(id) || hiddenNodeIds.has(id) || n.kind !== kind) continue;
              if (n.isGroup && n.properties?.is_group === 'true') {
                const mc = parseInt(n.properties.member_count || '1', 10);
                count += Number.isFinite(mc) && mc > 0 ? mc : 1;
              } else if (!n.isGroup) {
                count += 1;
              }
            }
            const meta = getEntityBadgeMeta(kind);
            return (
              <div
                key={`group-cat-${kind}`}
                className="visibility-group-item"
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  justifyContent: 'space-between',
                  padding: '5px 8px',
                  background: 'rgba(255, 255, 255, 0.04)',
                  border: '1px solid rgba(255, 255, 255, 0.08)',
                  borderRadius: 5,
                }}
              >
                <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
                  <EntityNodeBadge kind={kind} size={20} />
                  <span style={{ fontSize: '11px', fontWeight: 600, color: '#f1f5f9' }}>
                    {meta.label}s ({count})
                  </span>
                  <span style={{ fontSize: '9px', background: 'rgba(56, 189, 248, 0.15)', color: '#38bdf8', padding: '1px 4px', borderRadius: 3 }}>
                    Category
                  </span>
                </div>
                <button
                  type="button"
                  onClick={() => toggleTypeGrouping && toggleTypeGrouping(kind)}
                  title="Ungroup category"
                  style={{
                    background: 'none',
                    border: '1px solid rgba(255, 255, 255, 0.15)',
                    borderRadius: 3,
                    color: '#94a3b8',
                    fontSize: '10px',
                    padding: '1px 6px',
                    cursor: 'pointer',
                  }}
                >
                  Ungroup
                </button>
              </div>
            );
          })}

          {/* Smart Group Batches */}
          {smartBatches.map((batch) => (
            <div
              key={batch.batchId}
              style={{
                display: 'flex',
                flexDirection: 'column',
                gap: 4,
                padding: '6px 7px',
                background: 'rgba(124, 58, 237, 0.09)',
                border: '1px solid rgba(167, 139, 250, 0.28)',
                borderRadius: 6,
              }}
            >
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6 }}>
                <span style={{ fontSize: '10px', fontWeight: 700, color: '#ddd6fe', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap', display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                  <ZapIcon size={11} />
                  <span>{batch.label} ({batch.groups.length})</span>
                </span>
                <button
                  type="button"
                  onClick={() => {
                    if (deleteCustomGroupBatch) {
                      deleteCustomGroupBatch(batch.batchId);
                    } else if (deleteCustomGroup) {
                      for (const g of batch.groups) deleteCustomGroup(g.id);
                    }
                  }}
                  title="Ungroup all groups in this smart partition"
                  style={{
                    background: 'none',
                    border: '1px solid rgba(167, 139, 250, 0.35)',
                    borderRadius: 3,
                    color: '#c4b5fd',
                    fontSize: '9.5px',
                    padding: '1px 6px',
                    cursor: 'pointer',
                    flexShrink: 0,
                  }}
                >
                  Ungroup All
                </button>
              </div>
              {batch.groups.map((group) => {
                const memberCount = resolvedGroupCounts.get(group.id) ?? group.nodeIds.length;
                return (
                  <div
                    key={group.id}
                    className="visibility-group-item"
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'space-between',
                      padding: '4px 6px',
                      background: 'rgba(15, 23, 42, 0.45)',
                      border: '1px solid rgba(255, 255, 255, 0.06)',
                      borderRadius: 4,
                    }}
                  >
                    <div
                      style={{ display: 'flex', alignItems: 'center', gap: 6, cursor: onSelectGroupNode ? 'pointer' : 'default', minWidth: 0, flex: 1 }}
                      onClick={() => onSelectGroupNode?.(`group:custom:${group.id}`)}
                      title={`Inspect ${group.name}`}
                    >
                      <EntityNodeBadge kind="Group" size={18} />
                      <div style={{ minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                        <span style={{ fontSize: '10.5px', fontWeight: 600, color: '#e0e7ff' }}>
                          {group.name}
                        </span>
                        <span style={{ fontSize: '9.5px', color: '#a5b4fc', marginLeft: 4 }}>
                          ({memberCount})
                        </span>
                      </div>
                    </div>
                    <div style={{ display: 'flex', alignItems: 'center', gap: 4 }}>
                      <button
                        type="button"
                        onClick={() => toggleCustomGroupCollapse && toggleCustomGroupCollapse(group.id)}
                        title={group.collapsed ? 'Expand to individual nodes' : 'Collapse into summary node'}
                        style={{
                          background: group.collapsed ? 'rgba(56, 189, 248, 0.15)' : 'rgba(255, 255, 255, 0.06)',
                          border: `1px solid ${group.collapsed ? 'rgba(56, 189, 248, 0.4)' : 'rgba(255, 255, 255, 0.12)'}`,
                          borderRadius: 3,
                          color: group.collapsed ? '#38bdf8' : '#cbd5e1',
                          fontSize: '9.5px',
                          padding: '1px 5px',
                          cursor: 'pointer',
                        }}
                      >
                        {group.collapsed ? 'Expand' : 'Collapse'}
                      </button>
                      <button
                        type="button"
                        onClick={() => deleteCustomGroup && deleteCustomGroup(group.id)}
                        title="Remove group"
                        style={{
                          background: 'none',
                          border: 'none',
                          color: '#94a3b8',
                          fontSize: '11px',
                          padding: '1px 3px',
                          cursor: 'pointer',
                          lineHeight: 1,
                        }}
                      >
                        ✕
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>
          ))}

          {/* Standalone Manual / Live-Rule Custom Groups */}
          {standaloneCustomGroups.map((group) => {
            const memberCount = resolvedGroupCounts.get(group.id) ?? group.nodeIds.length;
            const isDynamic = Boolean(group.rule);
            return (
              <div
                key={group.id}
                className="visibility-group-item"
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  justifyContent: 'space-between',
                  padding: '5px 8px',
                  background: isDynamic ? 'rgba(124, 58, 237, 0.12)' : 'rgba(79, 70, 229, 0.12)',
                  border: `1px solid ${isDynamic ? 'rgba(167, 139, 250, 0.35)' : 'rgba(79, 70, 229, 0.35)'}`,
                  borderRadius: 5,
                }}
              >
                <div
                  style={{ display: 'flex', alignItems: 'center', gap: 6, cursor: onSelectGroupNode ? 'pointer' : 'default', minWidth: 0, flex: 1 }}
                  onClick={() => onSelectGroupNode?.(`group:custom:${group.id}`)}
                  title={isDynamic && group.rule?.query ? `Live rule: ${group.rule.query}` : `Inspect ${group.name}`}
                >
                  <EntityNodeBadge kind="Group" size={20} />
                  <div style={{ minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap', display: 'flex', alignItems: 'center', gap: 4 }}>
                    <span style={{ fontSize: '11px', fontWeight: 600, color: '#e0e7ff', overflow: 'hidden', textOverflow: 'ellipsis' }}>
                      {group.name}
                    </span>
                    <span style={{ fontSize: '9.5px', color: '#a5b4fc', flexShrink: 0 }}>
                      ({memberCount})
                    </span>
                    {isDynamic && (
                      <span style={{ fontSize: '8.5px', background: 'rgba(167, 139, 250, 0.2)', color: '#ddd6fe', padding: '1px 4px', borderRadius: 3, flexShrink: 0 }}>
                        Rule
                      </span>
                    )}
                  </div>
                </div>
                <div style={{ display: 'flex', alignItems: 'center', gap: 4 }}>
                  <button
                    type="button"
                    onClick={() => toggleCustomGroupCollapse && toggleCustomGroupCollapse(group.id)}
                    title={group.collapsed ? 'Expand to individual nodes' : 'Collapse into summary node'}
                    style={{
                      background: group.collapsed ? 'rgba(56, 189, 248, 0.15)' : 'rgba(255, 255, 255, 0.06)',
                      border: `1px solid ${group.collapsed ? 'rgba(56, 189, 248, 0.4)' : 'rgba(255, 255, 255, 0.12)'}`,
                      borderRadius: 3,
                      color: group.collapsed ? '#38bdf8' : '#cbd5e1',
                      fontSize: '10px',
                      padding: '1px 6px',
                      cursor: 'pointer',
                    }}
                  >
                    {group.collapsed ? 'Expand' : 'Collapse'}
                  </button>
                  <button
                    type="button"
                    onClick={() => deleteCustomGroup && deleteCustomGroup(group.id)}
                    title="Ungroup / Delete group"
                    style={{
                      background: 'none',
                      border: 'none',
                      color: '#94a3b8',
                      fontSize: '12px',
                      padding: '1px 4px',
                      cursor: 'pointer',
                      lineHeight: 1,
                    }}
                  >
                    ✕
                  </button>
                </div>
              </div>
            );
          })}

          {groupedTypes.size === 0 && customGroups.length === 0 && !isCreatingGroup && !isSmartGrouping && (
            <div style={{ fontSize: '10.5px', color: '#64748b', fontStyle: 'italic', padding: '2px 0' }}>
              No active groups. Use Smart to partition by key, click ⊞ on an entity type, or Shift+Click nodes.
            </div>
          )}
        </div>

        {/* "+ New Group" Creator Form */}
        {isCreatingGroup && (
          <form
            onSubmit={handleCreateGroupSubmit}
            style={{
              marginTop: 8,
              padding: '8px',
              background: 'rgba(0, 0, 0, 0.25)',
              border: '1px solid rgba(56, 189, 248, 0.25)',
              borderRadius: 6,
              display: 'flex',
              flexDirection: 'column',
              gap: 8,
            }}
          >
            <input
              type="text"
              placeholder="Group name (e.g. Order Subsystem)..."
              value={newGroupName}
              onChange={(e) => setNewGroupName(e.target.value)}
              style={{
                width: '100%',
                boxSizing: 'border-box',
                background: 'rgba(255, 255, 255, 0.06)',
                border: '1px solid rgba(255, 255, 255, 0.12)',
                borderRadius: 4,
                padding: '4px 8px',
                fontSize: '11px',
                color: '#f8fafc',
                outline: 'none',
              }}
            />

            <input
              type="text"
              placeholder="Filter entities (text, *wildcard*, /regex/)..."
              value={groupEntitySearch}
              onChange={(e) => setGroupEntitySearch(e.target.value)}
              style={{
                width: '100%',
                boxSizing: 'border-box',
                background: 'rgba(255, 255, 255, 0.04)',
                border: '1px solid rgba(255, 255, 255, 0.08)',
                borderRadius: 4,
                padding: '3px 6px',
                fontSize: '10.5px',
                color: '#cbd5e1',
                outline: 'none',
              }}
            />

            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', padding: '2px 0' }}>
              <span style={{ fontSize: '10px', color: '#94a3b8' }}>
                {availableNodesForGroup.length} matching
                {groupSelectedNodeIds.size > 0 && ` • ${groupSelectedNodeIds.size} selected`}
              </span>
              {availableNodesForGroup.length > 0 && (
                <button
                  type="button"
                  onClick={handleToggleSelectAllMatching}
                  style={{
                    background: areAllMatchingSelected ? 'rgba(239, 68, 68, 0.15)' : 'rgba(56, 189, 248, 0.15)',
                    border: `1px solid ${areAllMatchingSelected ? 'rgba(239, 68, 68, 0.35)' : 'rgba(56, 189, 248, 0.35)'}`,
                    borderRadius: 3,
                    color: areAllMatchingSelected ? '#fca5a5' : '#38bdf8',
                    fontSize: '10px',
                    fontWeight: 600,
                    padding: '1px 7px',
                    cursor: 'pointer',
                  }}
                  title={areAllMatchingSelected ? 'Deselect all matching entities' : 'Select all matching entities'}
                >
                  {areAllMatchingSelected ? 'Deselect Matching' : `Select All Matching (${availableNodesForGroup.length})`}
                </button>
              )}
            </div>

            <div
              style={{
                maxHeight: 160,
                overflowY: 'auto',
                display: 'flex',
                flexDirection: 'column',
                gap: 2,
                padding: '2px 0',
              }}
            >
              {availableNodesForGroup.map((node) => {
                const isSelected = groupSelectedNodeIds.has(node.id);
                return (
                  <label
                    key={node.id}
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      gap: 6,
                      fontSize: '11px',
                      padding: '3px 4px',
                      borderRadius: 3,
                      background: isSelected ? 'rgba(56, 189, 248, 0.12)' : 'transparent',
                      cursor: 'pointer',
                    }}
                  >
                    <input
                      type="checkbox"
                      checked={isSelected}
                      onChange={() => {
                        setGroupSelectedNodeIds((prev) => {
                          const next = new Set(prev);
                          if (next.has(node.id)) next.delete(node.id);
                          else next.add(node.id);
                          return next;
                        });
                      }}
                      style={{ cursor: 'pointer' }}
                    />
                    <EntityNodeBadge kind={node.kind} size={16} />
                    <span style={{ color: '#e2e8f0', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                      {node.displayName || node.name}
                    </span>
                  </label>
                );
              })}
            </div>

            {groupEntitySearch.trim().length > 0 && (
              <label
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: 6,
                  fontSize: '10.5px',
                  color: saveAsDynamicRule ? '#ddd6fe' : '#94a3b8',
                  cursor: 'pointer',
                }}
              >
                <input
                  type="checkbox"
                  checked={saveAsDynamicRule}
                  onChange={(e) => setSaveAsDynamicRule(e.target.checked)}
                  style={{ cursor: 'pointer' }}
                />
                <span>Save filter as live dynamic rule ({availableNodesForGroup.length} matching)</span>
              </label>
            )}

            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6, paddingTop: 4 }}>
              <span style={{ fontSize: '10px', color: '#94a3b8' }}>
                {saveAsDynamicRule && groupEntitySearch.trim()
                  ? `Live rule: ${availableNodesForGroup.length} matching`
                  : `${groupSelectedNodeIds.size} selected`}
              </span>
              <div style={{ display: 'flex', gap: 6 }}>
                <button
                  type="button"
                  onClick={() => setIsCreatingGroup(false)}
                  style={{
                    background: 'none',
                    border: 'none',
                    color: '#94a3b8',
                    fontSize: '11px',
                    cursor: 'pointer',
                    padding: '3px 8px',
                  }}
                >
                  Cancel
                </button>
                {(() => {
                  const useRule = saveAsDynamicRule && groupEntitySearch.trim().length > 0;
                  const count = useRule ? availableNodesForGroup.length : groupSelectedNodeIds.size;
                  return (
                    <button
                      type="button"
                      disabled={count === 0}
                      onClick={handleCreateGroupSubmit}
                      style={{
                        background: count > 0 ? (useRule ? '#7c3aed' : '#0284c7') : 'rgba(255, 255, 255, 0.08)',
                        color: count > 0 ? '#ffffff' : '#64748b',
                        border: 'none',
                        borderRadius: 4,
                        padding: '3px 10px',
                        fontSize: '11px',
                        fontWeight: 600,
                        cursor: count > 0 ? 'pointer' : 'default',
                      }}
                    >
                      {useRule ? `Create Rule (${count})` : `Create Group (${count})`}
                    </button>
                  );
                })()}
              </div>
            </div>
          </form>
        )}
      </div>

      {/* 3. Architectural Presets */}
      <div className="visibility-section">
        <div className="visibility-section-header">
          <span className="visibility-section-title">Architectural Presets</span>
          <span className="visibility-section-hint">High-level view filters</span>
        </div>
        <div className="visibility-presets-list">
          {props.customPresetsSlot}
          {/* Hide 1:1 Databases (C1/C2 only) */}
          {!hasCustomPresets && (
            <button
              type="button"
              className={`visibility-preset-item ${hideSingleConnectionDbs ? 'is-active' : ''}`}
              onClick={toggleSingleConnDbs}
              title="Hide dedicated databases connected to only 1 service, revealing only shared data stores"
            >
              <div className="visibility-preset-main">
                <EntityNodeBadge kind="Database" size={20} />
                <div className="visibility-preset-text">
                  <span className="visibility-preset-label">Hide 1:1 Databases</span>
                  <span className="visibility-preset-desc">
                    {entityTypeCounts.singleConnDbs > 0
                      ? `${entityTypeCounts.singleConnDbs} dedicated / ${entityTypeCounts.sharedDbs} shared`
                      : 'Leaves only shared databases'}
                  </span>
                </div>
              </div>
              <div className={`visibility-preset-toggle ${hideSingleConnectionDbs ? 'is-on' : ''}`}>
                {hideSingleConnectionDbs ? 'ON' : 'OFF'}
              </div>
            </button>
          )}

          {/* Mute Ubiquitous Foundation Library Edges */}
          {!hasCustomPresets && toggleMuteFoundationLibs && (entityTypeCounts.foundationLibs > 0 || !muteFoundationLibEdges) && (
            <button
              type="button"
              className={`visibility-preset-item ${muteFoundationLibEdges ? 'is-active' : ''}`}
              onClick={toggleMuteFoundationLibs}
              title={`Fade edges to ubiquitous foundation libraries (fan-in ≥ ${entityTypeCounts.foundationLibThreshold}) until hovered or selected`}
            >
              <div className="visibility-preset-main">
                <EntityNodeBadge kind="Library" size={20} />
                <div className="visibility-preset-text">
                  <span className="visibility-preset-label">Mute Foundation Lib Edges</span>
                  <span className="visibility-preset-desc">
                    {`${entityTypeCounts.foundationLibs} ubiquitous libs (fan-in ≥ ${entityTypeCounts.foundationLibThreshold}) — reveal on hover`}
                  </span>
                </div>
              </div>
              <div className={`visibility-preset-toggle ${muteFoundationLibEdges ? 'is-on' : ''}`}>
                {muteFoundationLibEdges ? 'ON' : 'OFF'}
              </div>
            </button>
          )}

          {/* Hide 1:1 Private Service Libraries */}
          {!hasCustomPresets && togglePrivateLibs && (entityTypeCounts.privateLibs > 0 || hidePrivateLibs) && (
            <button
              type="button"
              className={`visibility-preset-item ${hidePrivateLibs ? 'is-active' : ''}`}
              onClick={togglePrivateLibs}
              title="Hide internal libraries referenced by only 1 service, leaving shared contracts and foundation libraries"
            >
              <div className="visibility-preset-main">
                <EntityNodeBadge kind="Library" size={20} />
                <div className="visibility-preset-text">
                  <span className="visibility-preset-label">Hide 1:1 Private Libs</span>
                  <span className="visibility-preset-desc">
                    {`${entityTypeCounts.privateLibs} private / ${entityTypeCounts.sharedLibs} shared`}
                  </span>
                </div>
              </div>
              <div className={`visibility-preset-toggle ${hidePrivateLibs ? 'is-on' : ''}`}>
                {hidePrivateLibs ? 'ON' : 'OFF'}
              </div>
            </button>
          )}

          {/* Hide Ubiquitous Foundation Libraries */}
          {!hasCustomPresets && toggleFoundationLibs && (entityTypeCounts.foundationLibs > 0 || hideFoundationLibs) && (
            <button
              type="button"
              className={`visibility-preset-item ${hideFoundationLibs ? 'is-active' : ''}`}
              onClick={toggleFoundationLibs}
              title={`Hide ubiquitous foundation libraries (fan-in ≥ ${entityTypeCounts.foundationLibThreshold}) completely`}
            >
              <div className="visibility-preset-main">
                <EntityNodeBadge kind="Library" size={20} />
                <div className="visibility-preset-text">
                  <span className="visibility-preset-label">Hide Foundation Libs</span>
                  <span className="visibility-preset-desc">
                    {`${entityTypeCounts.foundationLibs} platform/core libs (fan-in ≥ ${entityTypeCounts.foundationLibThreshold})`}
                  </span>
                </div>
              </div>
              <div className={`visibility-preset-toggle ${hideFoundationLibs ? 'is-on' : ''}`}>
                {hideFoundationLibs ? 'ON' : 'OFF'}
              </div>
            </button>
          )}

          {/* Hide Isolated Components */}
          <button
            type="button"
            className={`visibility-preset-item ${hideIsolatedNodes ? 'is-active' : ''}`}
            onClick={toggleIsolated}
            title="Hide isolated components that have zero inbound or outbound connections"
          >
            <div className="visibility-preset-main">
              <span className="visibility-preset-icon"><LayersIcon size={13} /></span>
              <div className="visibility-preset-text">
                <span className="visibility-preset-label">Hide Isolated</span>
                <span className="visibility-preset-desc">Nodes with 0 calls or dependencies</span>
              </div>
            </div>
            <div className={`visibility-preset-toggle ${hideIsolatedNodes ? 'is-on' : ''}`}>
              {hideIsolatedNodes ? 'ON' : 'OFF'}
            </div>
          </button>

          {/* Transitive Messaging Calls (C1/C2 only) */}
          {!hasCustomPresets && (
            <button
              type="button"
              className={`visibility-preset-item ${showTransitiveEdges ? 'is-active' : ''}`}
              onClick={toggleTransitive}
              title="Show or hide direct interaction chords between services through message topics"
            >
              <div className="visibility-preset-main">
                <span className="visibility-preset-icon">╌</span>
                <div className="visibility-preset-text">
                  <span className="visibility-preset-label">Transitive Messaging</span>
                  <span className="visibility-preset-desc">
                    {entityTypeCounts.transitiveCalls > 0
                      ? `${entityTypeCounts.transitiveCalls} cross-topic calls`
                      : 'Direct producer-consumer chords'}
                  </span>
                </div>
              </div>
              <div className={`visibility-preset-toggle ${showTransitiveEdges ? 'is-on' : ''}`}>
                {showTransitiveEdges ? 'ON' : 'OFF'}
              </div>
            </button>
          )}
        </div>
      </div>

      {/* 3. Hidden Items List */}
      <div className="visibility-section" style={{ flex: '1 0 auto', minHeight: 0, display: 'flex', flexDirection: 'column' }}>
        <div className="visibility-section-header">
          <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
            <span className="visibility-section-title">Hidden Entities</span>
            <span
              className="tab-badge"
              style={{
                backgroundColor: allHiddenItems.length > 0 ? 'rgba(239, 68, 68, 0.25)' : 'rgba(16, 185, 129, 0.2)',
                color: allHiddenItems.length > 0 ? '#fca5a5' : '#6ee7b7',
                border: `1px solid ${allHiddenItems.length > 0 ? 'rgba(239, 68, 68, 0.4)' : 'rgba(16, 185, 129, 0.35)'}`,
                fontSize: '9.5px',
                padding: '1px 5px',
              }}
            >
              {allHiddenItems.length}
            </span>
          </div>
          {allHiddenItems.length > 0 && (
            <button
              type="button"
              className="visibility-restore-btn"
              onClick={restoreAllHiddenNodes}
              title="Restore all hidden entities to graph"
            >
              <RotateCcwIcon size={11} />
              <span>Restore All</span>
            </button>
          )}
        </div>

        {allHiddenItems.length > 3 && (
          <div className="domain-hidden-search-wrap" style={{ width: '100%', marginBottom: 6 }}>
            <input
              type="text"
              className="domain-hidden-search-input"
              placeholder="Filter hidden entities..."
              value={hiddenSearchQuery}
              onChange={(e) => setHiddenSearchQuery(e.target.value)}
            />
            {hiddenSearchQuery && (
              <button
                type="button"
                className="domain-hidden-search-clear"
                onClick={() => setHiddenSearchQuery('')}
                title="Clear filter"
              >
                <XIcon size={11} />
              </button>
            )}
          </div>
        )}

        <div className="domain-hidden-list">
          {filteredHiddenItems.map((item) => (
            <div
              key={item.id}
              className="domain-hidden-list-item"
              title={`${item.label} (${item.kind}, ${item.reasonTag}). Click ✕ to restore.`}
            >
              <EntityNodeBadge kind={item.kind} size={20} />
              <span className="hidden-item-name">{item.label}</span>
              {item.reasonTag && (
                <span className="hidden-reason-tag">{item.reasonTag}</span>
              )}
              <button
                type="button"
                className="hidden-item-unhide-btn"
                onClick={() => unhideNode?.(item.id)}
                title={`Restore ${item.label}`}
              >
                <XIcon size={11} />
              </button>
            </div>
          ))}

          {allHiddenItems.length === 0 && (
            <div className="domain-panel-empty-state" style={{ padding: '16px 8px' }}>
              <div className="domain-empty-card" style={{ padding: '12px' }}>
                <span className="domain-empty-icon"><EyeIcon size={20} /></span>
                <h4 className="domain-empty-title" style={{ fontSize: '11.5px', margin: '4px 0' }}>All Entities Visible</h4>
                <p className="domain-empty-desc" style={{ fontSize: '10.5px' }}>
                  Use the quick toggles and presets above to hide services, tests, or databases.
                </p>
              </div>
            </div>
          )}

          {allHiddenItems.length > 0 && filteredHiddenItems.length === 0 && (
            <div className="domain-hidden-empty">No matching hidden items</div>
          )}
        </div>
      </div>
      </div>
    </div>
  );

  return (
    <FloatingPanel
      dock="top-right"
      isCollapsed={isHiddenPanelCollapsed}
      onToggleCollapse={setIsHiddenPanelCollapsed}
      icon={<EyeIcon size={14} />}
      title="Visibility"
      badge={
        <span
          className="floating-dock-badge"
          style={{
            backgroundColor: allHiddenItems.length > 0 ? 'rgba(239, 68, 68, 0.2)' : 'rgba(16, 185, 129, 0.2)',
            color: allHiddenItems.length > 0 ? '#fca5a5' : '#6ee7b7',
            border: `1px solid ${allHiddenItems.length > 0 ? 'rgba(239, 68, 68, 0.35)' : 'rgba(16, 185, 129, 0.35)'}`,
            fontSize: '10px',
            padding: '1px 6px',
          }}
        >
          {allHiddenItems.length > 0 ? `${allHiddenItems.length} hidden` : 'All Visible'}
        </span>
      }
      collapsedTitle={`Visibility (${allHiddenItems.length})`}
      collapsedIcon={<EyeIcon size={13} />}
      collapseTooltip="Collapse visibility panel"
      expandTooltip={`Click to expand visibility panel (${allHiddenItems.length} hidden)`}
      headerActions={
        <>
          {hasAnyFiltersOrHidden ? (
            <button
              type="button"
              className="floating-dock-btn action-btn hidden-panel-restore-all-btn"
              onClick={restoreAllHiddenNodes}
              title="Restore all hidden entities to graph"
            >
              <RotateCcwIcon size={12} />
              <span>Restore All</span>
            </button>
          ) : null}
          {props.appearanceSection ? (
            <button
              type="button"
              className={`floating-dock-btn settings-gear-btn ${isSettingsOpen ? 'is-open' : ''}`}
              onClick={(e) => {
                e.stopPropagation();
                setIsSettingsOpen((prev) => !prev);
              }}
              title="Node & Edge Style Settings (Representation, sizing, curvature, font size)"
              aria-label="Node & Edge Style Settings"
            >
              <SettingsIcon size={13} />
              {!isSettingsOpen && props.hasCustomAppearance && <span className="settings-gear-dot" />}
            </button>
          ) : null}
        </>
      }
      className="domain-hidden-panel no-body-padding"
      width={360}
      minWidth={280}
      maxWidth={700}
      persistKey="ce_visibility_panel"
      docked={props.docked}
      onClose={props.onClose}
    >
      {content}
    </FloatingPanel>
  );
};

// Re-export as DomainHiddenPanel for backwards compatibility
export const DomainHiddenPanel = DomainVisibilityPanel;
