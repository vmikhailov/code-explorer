import React, { memo, useState, useRef, useEffect, useLayoutEffect, useMemo } from 'react';
import { Handle, Position, useUpdateNodeInternals } from '@xyflow/react';
import { GraphNode } from '../../../../proto/types';
import type { EdgeCategory } from './ProjectFlowView';
import {
  ZapIcon,
  MailIcon,
  DatabaseIcon,
  BookOpenIcon,
  PackageIcon,
  FileTextIcon,
  CrosshairIcon,
  ChevronUpIcon,
  ChevronDownIcon,
  XIcon,
  ArrowDownLeftIcon,
  ArrowUpRightIcon,
  LinkIcon,
} from './Icons';

export interface NodeCommsSummary {
  callsOut: Array<{ id: string; name: string; type?: string; filePath?: string }>;
  acceptsIn: Array<{ id: string; name: string; type?: string; filePath?: string }>;
  libsOut: Array<{ id: string; name: string }>;
  libsIn?: Array<{ id: string; name: string; filePath?: string }>;
  dbOut: Array<{ id: string; name: string; dbType?: string }>;
  dbIn?: Array<{ id: string; name: string; type?: string; filePath?: string }>;
  messagesOut: Array<{ id: string; name: string }>;
  messagesIn: Array<{ id: string; name: string }>;
}

export interface ProjectCardProtocolRow {
  id: string;
  categoryType: EdgeCategory;
  protocol: string;
  icon: React.ReactNode;
  left: {
    hasHandle: boolean;
    handleId: string;
    category: string;
    verb: string;
    count: number;
    color: string;
    active: boolean;
  };
  right: {
    hasHandle: boolean;
    handleId: string;
    category: string;
    verb: string;
    count: number;
    color: string;
    active: boolean;
  };
}

export interface ProjectCardData {
  graphNode: GraphNode;
  level: number;
  isCenter: boolean;
  inCount?: number;
  outCount?: number;
  isExpanded?: boolean;
  onToggleExpand?: (projectName: string, projectId?: string) => void;
  comms?: NodeCommsSummary;
  activeCategories?: string[];
  onToggleCategory?: (projectName: string, category: string, projectId?: string, currentlyActive?: boolean) => void;
  onFocusProject?: (projectName: string) => void;
  onOpenFile?: (filePath: string, lineStart?: number) => void;
  visibleEdgeTypes?: Record<EdgeCategory, boolean>;
  onSelectNode?: (node: GraphNode) => void;
  isSelected?: boolean;
  /** Optional overrides for generalized Flow views (CI/CD, Infrastructure, Data Lineage) */
  customBadgeLabel?: string;
  customBadgeColor?: string;
  customSecondaryBadge?: string;
  customCommRows?: ProjectCardProtocolRow[];
  isDimmed?: boolean;
  isHighlighted?: boolean;
}

export const ProjectCardNode = memo((props: any) => {
  const nodeData = props.data as ProjectCardData;
  const {
    graphNode,
    level,
    isCenter,
    inCount = 0,
    outCount = 0,
    isExpanded,
    onToggleExpand,
    comms,
    activeCategories = [],
    onToggleCategory,
    onFocusProject,
    onOpenFile,
    visibleEdgeTypes,
    onSelectNode,
    isSelected,
    customBadgeLabel,
    customBadgeColor,
    customSecondaryBadge,
    customCommRows,
    isDimmed,
    isHighlighted,
  } = nodeData;

  const [showCommsPopover, setShowCommsPopover] = useState(false);
  const [localExpanded, setLocalExpanded] = useState(false);
  const cardRef = useRef<HTMLDivElement>(null);

  const isExternalRefs = graphNode.kind === 'ExternalReferences';
  const isDatabase = graphNode.kind === 'Database';
  const isPackage = graphNode.kind === 'Package';
  const isTopic = graphNode.kind === 'Topic' || graphNode.properties?.role === 'topic';

  const isCardExpanded = isExternalRefs
    ? (isExpanded ?? localExpanded)
    : !isPackage && (isExpanded ?? localExpanded);

  const packageList: Array<{ id?: string; name: string; version?: string; type?: string }> = useMemo(() => {
    if (!isExternalRefs || !graphNode.properties?.packages) return [];
    try {
      return JSON.parse(graphNode.properties.packages);
    } catch {
      return [];
    }
  }, [isExternalRefs, graphNode.properties?.packages]);

  const [filterQuery, setFilterQuery] = useState('');

  const filteredPackages = useMemo(() => {
    if (!filterQuery) return packageList;
    const q = filterQuery.toLowerCase();
    return packageList.filter(
      (p) => p.name.toLowerCase().includes(q) || (p.version && p.version.toLowerCase().includes(q))
    );
  }, [packageList, filterQuery]);

  const activeCategoriesSet = new Set(activeCategories);

  const inboundCallsCount = comms?.acceptsIn.length ?? 0;
  const inboundLibsCount = comms?.libsIn?.length ?? 0;
  const inboundEventsCount = comms?.messagesIn.length ?? 0;

  const callsOutCount = comms?.callsOut.length ?? 0;
  const rawPkgCount = parseInt(graphNode.properties?.package_count || '0', 10) || 0;
  const libsOutCount = Math.max(comms?.libsOut.length ?? 0, rawPkgCount);
  const messagesOutCount = comms?.messagesOut.length ?? 0;
  const dbOutCount = comms?.dbOut.length ?? 0;

  const totalCommsCount =
    callsOutCount +
    inboundCallsCount +
    libsOutCount +
    inboundLibsCount +
    messagesOutCount +
    inboundEventsCount +
    dbOutCount;

  // Protocol Rows Definition matching:
  // Protocol Rows Definition matching:
  // (*) serves   -- API       -- calls (*)
  // (*) receives -- Messages  -- sends (*)
  // ( )          -- DB        -- uses (*)
  // (*) used by  -- Libraries -- uses (*)
  const commRows = useMemo(() => [
    {
      id: 'row-api',
      categoryType: 'service_call' as EdgeCategory,
      protocol: 'API',
      icon: <ZapIcon size={11} />,
      left: {
        hasHandle: true,
        handleId: 'target-calls',
        category: 'acceptsIn',
        verb: 'serves',
        count: inboundCallsCount,
        color: '#38bdf8',
        active: activeCategoriesSet.has('acceptsIn'),
      },
      right: {
        hasHandle: true,
        handleId: 'source-calls',
        category: 'callsOut',
        verb: 'calls',
        count: callsOutCount,
        color: '#38bdf8',
        active: activeCategoriesSet.has('callsOut'),
      },
    },
    {
      id: 'row-messages',
      categoryType: 'messaging' as EdgeCategory,
      protocol: 'Messages',
      icon: <MailIcon size={11} />,
      left: {
        hasHandle: true,
        handleId: 'target-events',
        category: 'messagesIn',
        verb: 'receives',
        count: inboundEventsCount,
        color: '#fbbf24',
        active: activeCategoriesSet.has('messagesIn'),
      },
      right: {
        hasHandle: true,
        handleId: 'source-events',
        category: 'messagesOut',
        verb: 'sends',
        count: messagesOutCount,
        color: '#fbbf24',
        active: activeCategoriesSet.has('messagesOut'),
      },
    },
    {
      id: 'row-db',
      categoryType: 'database' as EdgeCategory,
      protocol: 'DB',
      icon: <DatabaseIcon size={11} />,
      left: {
        hasHandle: false,
        handleId: 'target-none',
        category: 'none',
        verb: '',
        count: 0,
        color: '#64748b',
        active: false,
      },
      right: {
        hasHandle: true,
        handleId: 'source-db',
        category: 'dbOut',
        verb: 'uses',
        count: dbOutCount,
        color: '#c084fc',
        active: activeCategoriesSet.has('dbOut'),
      },
    },
    {
      id: 'row-libraries',
      categoryType: 'library' as EdgeCategory,
      protocol: 'Libraries',
      icon: <BookOpenIcon size={11} />,
      left: {
        hasHandle: true,
        handleId: 'target-libs',
        category: 'libsIn',
        verb: 'used by',
        count: inboundLibsCount,
        color: '#34d399',
        active: activeCategoriesSet.has('libsIn'),
      },
      right: {
        hasHandle: true,
        handleId: 'source-libs',
        category: 'libsOut',
        verb: 'uses',
        count: libsOutCount,
        color: '#34d399',
        active: activeCategoriesSet.has('libsOut'),
      },
    },
  ], [
    inboundCallsCount,
    callsOutCount,
    inboundEventsCount,
    messagesOutCount,
    dbOutCount,
    inboundLibsCount,
    libsOutCount,
    activeCategoriesSet,
  ]);

  // Generic filtering: when a connection type is hidden in the legend, omit its row from all cards
  const visibleCommRows = useMemo(() => {
    const sourceRows = customCommRows ?? commRows;
    return sourceRows.filter((row) => {
      if (!visibleEdgeTypes) return true;
      return visibleEdgeTypes[row.categoryType] !== false;
    });
  }, [customCommRows, commRows, visibleEdgeTypes]);

  const updateNodeInternals = useUpdateNodeInternals();
  useLayoutEffect(() => {
    if (!props.id) return;
    updateNodeInternals(props.id);
    const raf = requestAnimationFrame(() => {
      updateNodeInternals(props.id);
    });
    return () => cancelAnimationFrame(raf);
  }, [isCardExpanded, props.id, updateNodeInternals, visibleCommRows.length, inboundCallsCount, inboundEventsCount]);

  const handleOpenClick = (e: React.MouseEvent) => {
    e.stopPropagation();
    if (graphNode.filePath && onOpenFile) {
      onOpenFile(graphNode.filePath, graphNode.lineStart);
    }
  };

  const rawFramework = customSecondaryBadge ?? graphNode.properties?.framework ?? graphNode.properties?.frameworks ?? '';
  const framework = Array.isArray(rawFramework) ? rawFramework.join(', ') : String(rawFramework || '');

  const handleTitleClick = (e: React.MouseEvent) => {
    e.stopPropagation();
    if (!isCenter && !isPackage && onFocusProject) {
      onFocusProject(graphNode.name);
    }
  };

  const projectType = (graphNode.properties?.project_type || graphNode.properties?.language || '').toLowerCase();
  const isCli =
    graphNode.kind === 'CliTool' ||
    graphNode.properties?.role === 'CliTool' ||
    graphNode.properties?.role === 'clitool' ||
    graphNode.properties?.entity_type === 'clitool' ||
    graphNode.properties?.displayTag === ':CLI';

  const isLibrary =
    !isDatabase &&
    !isPackage &&
    !isTopic &&
    !isCli &&
    graphNode.kind !== 'ExternalService' &&
    (graphNode.properties?.is_library === 'true' ||
      projectType === 'library' ||
      graphNode.properties?.layer === 'layer_foundation' ||
      graphNode.properties?.layerId === 'layer_foundation');

  let badgeColor = '#c084fc';
  let badgeLabel = 'Project';

  if (isCli) {
    badgeColor = '#d97706';
    badgeLabel = 'CLI';
  } else if (isDatabase) {
    badgeColor = '#34d399';
    badgeLabel = graphNode.properties?.db_type || 'Database';
  } else if (isTopic) {
    badgeColor = '#fbbf24';
    const broker = (graphNode.properties?.broker_type || '').toLowerCase();
    badgeLabel = broker === 'rabbitmq' ? 'RabbitMQ' : (broker === 'gcp' ? 'Pub/Sub' : (broker === 'kafka' ? 'Kafka' : 'Topic'));
  } else if (graphNode.kind === 'ExternalService') {
    badgeColor = '#fbbf24';
    badgeLabel = 'Service';
  } else if (isPackage) {
    badgeColor = '#10b981';
    const pkgType = (graphNode.properties?.package_type || 'Package').toLowerCase();
    badgeLabel = pkgType === 'npm' ? 'npm' : (pkgType === 'nuget' ? 'NuGet' : pkgType.toUpperCase());
  } else if (projectType === 'go' || projectType === 'golang') {
    badgeColor = '#00add8';
    badgeLabel = 'Go';
  } else if (projectType === 'csharp' || projectType === 'cs' || projectType === 'dotnet') {
    badgeColor = '#a855f7';
    badgeLabel = 'C#';
  } else if (projectType === 'typescript' || projectType === 'ts') {
    badgeColor = '#3178c6';
    badgeLabel = 'TypeScript';
  } else if (projectType === 'javascript' || projectType === 'js') {
    badgeColor = '#f59e0b';
    badgeLabel = 'JavaScript';
  } else if (projectType === 'python' || projectType === 'py') {
    badgeColor = '#38bdf8';
    badgeLabel = 'Python';
  } else if (projectType === 'java') {
    badgeColor = '#ea580c';
    badgeLabel = 'Java';
  } else if (projectType === 'sql') {
    badgeColor = '#06b6d4';
    badgeLabel = 'SQL';
  } else if (framework) {
    badgeLabel = framework;
  }

  if (customBadgeLabel) {
    badgeLabel = customBadgeLabel;
  }
  if (customBadgeColor) {
    badgeColor = customBadgeColor;
  }

  if (isExternalRefs) {
    return (
      <div
        ref={cardRef}
        className={`project-card external-refs-card ${isCardExpanded ? 'is-expanded' : 'is-compact'} ${isSelected ? 'is-selected' : ''}`}
        onClick={(e) => {
          e.stopPropagation();
          onSelectNode?.(graphNode);
        }}
      >
        <Handle
          id="target-default"
          type="target"
          position={Position.Left}
          className="flow-handle center-handle target-handle"
          isConnectable={false}
          style={{ top: isCardExpanded ? '28px' : '50%' }}
          title={`Inbound (${packageList.length} external references)`}
        />
        <Handle
          id="target-libs"
          type="target"
          position={Position.Left}
          className="flow-handle"
          isConnectable={false}
          style={{ top: isCardExpanded ? '28px' : '50%', opacity: 0, pointerEvents: 'none' }}
        />
        <div className="card-top-box">
          <div className="project-card-header">
            <div className="project-card-badges">
              <span
                className="project-badge"
                style={{ backgroundColor: '#10b98118', color: '#10b981', borderColor: '#10b98144' }}
                title="External References"
              >
                External
              </span>
              <span
                className="project-badge"
                style={{ backgroundColor: '#64748b18', color: '#94a3b8', borderColor: '#64748b33', fontSize: '10px' }}
                title={`${packageList.length} packages`}
              >
                {packageList.length} pkgs
              </span>
            </div>
            <div className="card-top-actions">
              <button
                className="card-icon-link toggle-expand-btn"
                onClick={(e) => {
                  e.stopPropagation();
                  if (onToggleExpand) {
                    onToggleExpand(graphNode.name, graphNode.id);
                  } else {
                    setLocalExpanded((v) => !v);
                  }
                }}
                title={isCardExpanded ? 'Collapse packages list' : 'Expand packages list'}
              >
                {isCardExpanded ? <ChevronUpIcon size={12} /> : <ChevronDownIcon size={12} />}
              </button>
            </div>
          </div>
          <div className="project-card-title" style={{ display: 'flex', alignItems: 'center', gap: 5 }}>
            <PackageIcon size={13} />
            <span>{graphNode.name}</span>
          </div>
        </div>

        {isCardExpanded && (
          <div className="ext-refs-body">
            {packageList.length > 6 && (
              <div className="ext-refs-search-box">
                <input
                  type="text"
                  className="ext-refs-search-input"
                  placeholder="Filter references..."
                  value={filterQuery}
                  onChange={(e) => setFilterQuery(e.target.value)}
                  onClick={(e) => e.stopPropagation()}
                />
              </div>
            )}
            <div className="ext-refs-list">
              {filteredPackages.map((pkg, idx) => (
                <div key={pkg.id || `${pkg.name}-${idx}`} className="ext-refs-item" title={pkg.name}>
                  <span className="ext-refs-name">{pkg.name}</span>
                  {pkg.version && <span className="ext-refs-version">{pkg.version}</span>}
                  {pkg.type && <span className="ext-refs-type">{pkg.type}</span>}
                </div>
              ))}
              {filteredPackages.length === 0 && (
                <div className="ext-refs-empty">No matching packages</div>
              )}
            </div>
          </div>
        )}
      </div>
    );
  }

  return (
    <div
      ref={cardRef}
      className={`project-card ${isCenter ? 'center-hero' : ''} ${isCardExpanded ? 'is-expanded' : 'is-compact'} ${showCommsPopover ? 'has-open-popover' : ''} ${isSelected ? 'is-selected' : ''}`}
      style={{
        opacity: isDimmed ? 0.25 : 1,
        borderColor: isHighlighted ? '#38bdf8' : undefined,
        boxShadow: isHighlighted ? '0 0 16px rgba(56, 189, 248, 0.35)' : undefined,
        transition: 'opacity 0.14s ease, border-color 0.2s ease, box-shadow 0.2s ease',
      }}
      onClick={(e) => {
        e.stopPropagation();
        onSelectNode?.(graphNode);
      }}
      onDoubleClick={(e) => {
        e.stopPropagation();
        if (!isCenter && !isPackage && onFocusProject) {
          onFocusProject(graphNode.name);
        }
      }}
    >
      {/* Top Part of the Box */}
      <div className="card-top-box">
        {/* In Collapsed mode, all connections jump to the center of this top part */}
        {!isCardExpanded && (
          <>
            <Handle
              id="target-default"
              type="target"
              position={Position.Left}
              className="flow-handle center-handle target-handle"
              isConnectable={false}
              style={{ top: '50%' }}
              onClick={(e) => {
                e.stopPropagation();
                if (isDatabase && inboundCallsCount > 0 && onToggleCategory) {
                  onToggleCategory(graphNode.name, 'acceptsIn', graphNode.id, activeCategoriesSet.has('acceptsIn'));
                } else if (isTopic && (inboundEventsCount > 0 || messagesOutCount > 0) && onToggleCategory) {
                  const isActive = activeCategoriesSet.has('messagesIn') || activeCategoriesSet.has('messagesOut');
                  if (inboundEventsCount > 0) onToggleCategory(graphNode.name, 'messagesIn', graphNode.id, isActive);
                  if (messagesOutCount > 0) onToggleCategory(graphNode.name, 'messagesOut', graphNode.id, isActive);
                }
              }}
              title={
                isDatabase
                  ? `Inbound (${inboundCallsCount} connected services) — Click to toggle on diagram`
                  : isTopic
                  ? `Connected Services (${inboundEventsCount + messagesOutCount}) — Click to toggle on diagram`
                  : inboundCallsCount + inboundEventsCount > 0
                  ? `Inbound (${inboundCallsCount + inboundEventsCount})`
                  : 'Inbound'
              }
            />
            <Handle
              id="source-default"
              type="source"
              position={Position.Right}
              className="flow-handle center-handle source-handle"
              isConnectable={false}
              style={{ top: '50%' }}
              title={callsOutCount + dbOutCount + messagesOutCount + libsOutCount > 0 ? `Outbound (${callsOutCount + dbOutCount + messagesOutCount + libsOutCount})` : 'Outbound'}
            />
            {/* Hidden fallback handles so any typed edge routes to top-center when collapsed */}
            {['target-calls', 'target-events', 'target-libs'].map((id) => (
              <Handle
                key={`hidden-in-${id}`}
                id={id}
                type="target"
                position={Position.Left}
                className="flow-handle"
                isConnectable={false}
                style={{ top: '50%', opacity: 0, pointerEvents: 'none' }}
              />
            ))}
            {['source-calls', 'source-events', 'source-db', 'source-libs'].map((id) => (
              <Handle
                key={`hidden-out-${id}`}
                id={id}
                type="source"
                position={Position.Right}
                className="flow-handle"
                isConnectable={false}
                style={{ top: '50%', opacity: 0, pointerEvents: 'none' }}
              />
            ))}
          </>
        )}

        {/* Top row: badge + actions */}
      <div className="project-card-header">
        <div className="project-card-badges">
          <span
            className="project-badge"
            style={{ backgroundColor: `${badgeColor}18`, color: badgeColor, borderColor: `${badgeColor}44` }}
            title={badgeLabel}
          >
            {badgeLabel}
          </span>
          {isLibrary && (
            <span
              className="project-badge"
              style={{ backgroundColor: '#34d39918', color: '#34d399', borderColor: '#34d39944' }}
              title="Library"
            >
              Library
            </span>
          )}
          {framework && framework.toLowerCase() !== badgeLabel.toLowerCase() && (
            <span
              className="project-badge"
              style={{ backgroundColor: '#64748b18', color: '#94a3b8', borderColor: '#64748b33', fontSize: '10px' }}
              title={framework}
            >
              {framework}
            </span>
          )}
        </div>
        <div className="card-top-actions">
          {!isPackage && (
            <button
              className="card-icon-link toggle-expand-btn"
              onClick={(e) => {
                e.stopPropagation();
                if (isDatabase && !isCardExpanded && onToggleCategory && !activeCategoriesSet.has('acceptsIn')) {
                  onToggleCategory(graphNode.name, 'acceptsIn', graphNode.id, false);
                } else if (isTopic && !isCardExpanded && onToggleCategory) {
                  if (!activeCategoriesSet.has('messagesIn') && inboundEventsCount > 0) {
                    onToggleCategory(graphNode.name, 'messagesIn', graphNode.id, false);
                  }
                  if (!activeCategoriesSet.has('messagesOut') && messagesOutCount > 0) {
                    onToggleCategory(graphNode.name, 'messagesOut', graphNode.id, false);
                  }
                }
                if (onToggleExpand) {
                  onToggleExpand(graphNode.name, graphNode.id);
                } else {
                  setLocalExpanded((v) => !v);
                }
              }}
              title={isCardExpanded ? 'Collapse connection details' : 'Expand connection details'}
            >
              {isCardExpanded ? <ChevronUpIcon size={12} /> : <ChevronDownIcon size={12} />}
            </button>
          )}
          {totalCommsCount > 0 && !isPackage && (
            <button
              className={`card-icon-link comms-btn ${showCommsPopover ? 'active' : ''}`}
              onClick={(e) => {
                e.stopPropagation();
                setShowCommsPopover((v) => !v);
              }}
              title={`View all communications (${totalCommsCount})`}
            >
              <ZapIcon size={12} />
            </button>
          )}
          {graphNode.filePath && (
            <button
              className="card-icon-link"
              onClick={handleOpenClick}
              title={`Open code: ${graphNode.filePath}`}
            >
              <FileTextIcon size={12} />
            </button>
          )}
          {!isCenter && !isPackage && (
            <button
              className="card-icon-link"
              onClick={handleTitleClick}
              title={`Center focus on ${graphNode.name}`}
            >
              <CrosshairIcon size={12} />
            </button>
          )}
        </div>
      </div>

      {/* Project Title */}
      <div
        className={`project-card-title ${!isCenter && !isPackage ? 'clickable-title' : ''}`}
        onClick={handleTitleClick}
        title={!isCenter && !isPackage ? `Click to center focus on ${graphNode.name}` : (graphNode.displayName || graphNode.name)}
        style={(isTopic || isDatabase) ? { display: 'flex', alignItems: 'center', gap: 5 } : undefined}
      >
        {isTopic && <MailIcon size={13} />}
        {isDatabase && <DatabaseIcon size={13} />}
        <span>{graphNode.displayName || graphNode.name}</span>
      </div>
    </div>

      {/* Floating Interactive Comms Popover */}
      {showCommsPopover && comms && (
        <div className="card-comms-popover" onClick={(e) => e.stopPropagation()}>
          <div className="comms-popover-header">
            <span className="comms-popover-title">Communications: {graphNode.name}</span>
            <button
              className="comms-popover-close"
              onClick={() => setShowCommsPopover(false)}
              title="Close"
            >
              <XIcon size={12} />
            </button>
          </div>
          <div className="comms-popover-body">
            {comms.callsOut.length > 0 && (
              <div className="comms-section">
                <div className="comms-section-label calls" style={{ display: 'flex', alignItems: 'center', gap: 5 }}>
                  <ZapIcon size={11} /> Calls Services ({comms.callsOut.length})
                </div>
                <div className="comms-chips-wrap">
                  {comms.callsOut.map((c) => (
                    <span
                      key={c.id}
                      className="comms-item-badge"
                      onClick={() => {
                        onFocusProject?.(c.name);
                      }}
                      title={c.name}
                    >
                      {c.name}
                    </span>
                  ))}
                </div>
              </div>
            )}
            {comms.acceptsIn.length > 0 && (
              <div className="comms-section">
                <div className="comms-section-label accepts" style={{ display: 'flex', alignItems: 'center', gap: 5 }}>
                  <ArrowDownLeftIcon size={11} />
                  {isDatabase ? 'Connected Services' : 'Accepts Inbound'} ({comms.acceptsIn.length})
                </div>
                <div className="comms-chips-wrap">
                  {comms.acceptsIn.map((c) => (
                    <span
                      key={c.id}
                      className="comms-item-badge"
                      onClick={() => {
                        onFocusProject?.(c.name);
                      }}
                      title={c.name}
                    >
                      {c.name}
                    </span>
                  ))}
                </div>
              </div>
            )}
            {comms.dbOut.length > 0 && (
              <div className="comms-section">
                <div className="comms-section-label db" style={{ display: 'flex', alignItems: 'center', gap: 5 }}>
                  <DatabaseIcon size={11} /> Databases ({comms.dbOut.length})
                </div>
                <div className="comms-chips-wrap">
                  {comms.dbOut.map((d) => (
                    <span key={d.id} className="comms-item-badge db" title={`${d.name} (${d.dbType || 'Database'})`}>
                      {d.name}
                    </span>
                  ))}
                </div>
              </div>
            )}
            {comms.messagesOut.length > 0 && (
              <div className="comms-section">
                <div className="comms-section-label msg" style={{ display: 'flex', alignItems: 'center', gap: 5 }}>
                  <MailIcon size={11} /> Sends Messages ({comms.messagesOut.length})
                </div>
                <div className="comms-chips-wrap">
                  {comms.messagesOut.map((m) => (
                    <span key={m.id} className="comms-item-badge msg" title={m.name}>
                      {m.name}
                    </span>
                  ))}
                </div>
              </div>
            )}
            {comms.messagesIn.length > 0 && (
              <div className="comms-section">
                <div className="comms-section-label msg" style={{ display: 'flex', alignItems: 'center', gap: 5 }}>
                  <MailIcon size={11} /> Receives Messages ({comms.messagesIn.length})
                </div>
                <div className="comms-chips-wrap">
                  {comms.messagesIn.map((m) => (
                    <span key={m.id} className="comms-item-badge msg" title={m.name}>
                      {m.name}
                    </span>
                  ))}
                </div>
              </div>
            )}
            {comms.libsOut.length > 0 && (
              <div className="comms-section">
                <div className="comms-section-label lib" style={{ display: 'flex', alignItems: 'center', gap: 5 }}>
                  <BookOpenIcon size={11} /> Libraries Used ({comms.libsOut.length})
                </div>
                <div className="comms-chips-wrap">
                  {comms.libsOut.map((l) => (
                    <span
                      key={l.id}
                      className="comms-item-badge lib"
                      onClick={() => {
                        if (!l.id.startsWith('ws:pkg:') && !l.id.startsWith('workspace:package:')) {
                          onFocusProject?.(l.name);
                        }
                      }}
                      title={l.name}
                    >
                      {l.name}
                    </span>
                  ))}
                </div>
              </div>
            )}
          </div>
        </div>
      )}

      {/* Expandable Bottom Extension (Symmetric Protocol Matrix for standard services) */}
      {isCardExpanded && !isDatabase && !isTopic && visibleCommRows.length > 0 && (
        <div className="card-bottom-extension card-protocol-matrix">
          {visibleCommRows.map((row) => (
            <div key={row.id} className="protocol-row">
              {/* Left Handle attached directly to row at exact card edge */}
              {row.left.hasHandle && (
                <Handle
                  id={row.left.handleId}
                  type="target"
                  position={Position.Left}
                  className={`flow-handle typed-handle handle-${row.left.category} ${row.left.count === 0 ? 'is-empty' : ''}`}
                  isConnectable={false}
                  onClick={(e) => {
                    e.stopPropagation();
                    if (row.left.count > 0 && onToggleCategory) {
                      onToggleCategory(graphNode.name, row.left.category, graphNode.id, row.left.active);
                    }
                  }}
                  onMouseDown={(e) => {
                    e.stopPropagation();
                  }}
                  title={
                    row.left.count > 0
                      ? `${row.left.verb} (${row.left.count}) — Click to toggle category`
                      : ''
                  }
                  style={{
                    top: '50%',
                    left: 0,
                    backgroundColor: row.left.count === 0 ? '#334155' : row.left.active ? row.left.color : '#1c1c24',
                    border: row.left.count === 0 ? '1.5px solid #475569' : row.left.active ? '1.5px solid #ffffff' : `2px solid ${row.left.color}`,
                    boxShadow: row.left.count > 0 && row.left.active ? `0 0 6px ${row.left.color}, 0 0 2px #fff` : 'none',
                    cursor: row.left.count > 0 ? 'pointer' : 'default',
                    pointerEvents: row.left.count > 0 ? 'auto' : 'none',
                  }}
                />
              )}

              {/* Left Cell: (*) serves [count] */}
              <div
                className={`protocol-cell cell-left ${!row.left.hasHandle ? 'is-placeholder' : ''} ${row.left.count === 0 ? 'is-empty' : ''} ${row.left.active ? 'is-active' : ''}`}
                onClick={(e) => {
                  e.stopPropagation();
                  if (row.left.hasHandle && row.left.count > 0 && onToggleCategory) {
                    onToggleCategory(graphNode.name, row.left.category, graphNode.id, row.left.active);
                  }
                }}
                title={
                  row.left.hasHandle
                    ? `${row.left.verb} (${row.left.count}) — Click to toggle category`
                    : ''
                }
              >
                {row.left.hasHandle ? (
                  <>
                    <span className="protocol-verb">{row.left.verb}</span>
                    <span
                      className="protocol-count"
                      style={{
                        color: row.left.count === 0 ? '#64748b' : row.left.color,
                        backgroundColor: row.left.count === 0 ? 'transparent' : `${row.left.color}1c`,
                        borderColor: row.left.count === 0 ? '#334155' : `${row.left.color}44`,
                      }}
                    >
                      {row.left.count}
                    </span>
                  </>
                ) : (
                  <span className="protocol-placeholder">( )</span>
                )}
              </div>

              {/* Center Protocol Badge without minuses */}
              <div className="protocol-center">
                <span className="protocol-tag">
                  <span className="protocol-icon">{row.icon}</span>
                  <span className="protocol-name">{row.protocol}</span>
                </span>
              </div>

              {/* Right Cell: [count] calls (*) */}
              <div
                className={`protocol-cell cell-right ${!row.right.hasHandle ? 'is-placeholder' : ''} ${row.right.count === 0 ? 'is-empty' : ''} ${row.right.active ? 'is-active' : ''}`}
                onClick={(e) => {
                  e.stopPropagation();
                  if (row.right.hasHandle && row.right.count > 0 && onToggleCategory) {
                    onToggleCategory(graphNode.name, row.right.category, graphNode.id, row.right.active);
                  }
                }}
                title={
                  row.right.hasHandle
                    ? `${row.right.verb} (${row.right.count}) — Click to toggle category`
                    : ''
                }
              >
                {row.right.hasHandle && (
                  <>
                    <span
                      className="protocol-count"
                      style={{
                        color: row.right.count === 0 ? '#64748b' : row.right.color,
                        backgroundColor: row.right.count === 0 ? 'transparent' : `${row.right.color}1c`,
                        borderColor: row.right.count === 0 ? '#334155' : `${row.right.color}44`,
                      }}
                    >
                      {row.right.count}
                    </span>
                    <span className="protocol-verb">{row.right.verb}</span>
                  </>
                )}
              </div>

              {/* Right Handle attached directly to row at exact card edge */}
              {row.right.hasHandle && (
                <Handle
                  id={row.right.handleId}
                  type="source"
                  position={Position.Right}
                  className={`flow-handle typed-handle handle-${row.right.category} ${row.right.count === 0 ? 'is-empty' : ''}`}
                  isConnectable={false}
                  onClick={(e) => {
                    e.stopPropagation();
                    if (row.right.count > 0 && onToggleCategory) {
                      onToggleCategory(graphNode.name, row.right.category, graphNode.id, row.right.active);
                    }
                  }}
                  onMouseDown={(e) => {
                    e.stopPropagation();
                  }}
                  title={
                    row.right.count > 0
                      ? `${row.right.verb} (${row.right.count}) — Click to toggle category`
                      : ''
                  }
                  style={{
                    top: '50%',
                    right: 0,
                    backgroundColor: row.right.count === 0 ? '#334155' : row.right.active ? row.right.color : '#1c1c24',
                    border: row.right.count === 0 ? '1.5px solid #475569' : row.right.active ? '1.5px solid #ffffff' : `2px solid ${row.right.color}`,
                    boxShadow: row.right.count > 0 && row.right.active ? `0 0 6px ${row.right.color}, 0 0 2px #fff` : 'none',
                    cursor: row.right.count > 0 ? 'pointer' : 'default',
                    pointerEvents: row.right.count > 0 ? 'auto' : 'none',
                  }}
                />
              )}
            </div>
          ))}
        </div>
      )}

      {/* Expandable Bottom Extension for Database */}
      {isCardExpanded && isDatabase && (
        <div className="card-bottom-extension database-card-extension">
          <div className="database-connections-header">
            <Handle
              id="target-calls"
              type="target"
              position={Position.Left}
              className={`flow-handle typed-handle handle-acceptsIn ${inboundCallsCount === 0 ? 'is-empty' : ''}`}
              isConnectable={false}
              onClick={(e) => {
                e.stopPropagation();
                if (inboundCallsCount > 0 && onToggleCategory) {
                  onToggleCategory(graphNode.name, 'acceptsIn', graphNode.id, activeCategoriesSet.has('acceptsIn'));
                }
              }}
              title={inboundCallsCount > 0 ? `Connected Services (${inboundCallsCount}) — Click to toggle on diagram` : 'No connected services'}
              style={{
                top: '50%',
                left: 0,
                backgroundColor: inboundCallsCount === 0 ? '#334155' : activeCategoriesSet.has('acceptsIn') ? '#34d399' : '#1c1c24',
                border: inboundCallsCount === 0 ? '1.5px solid #475569' : activeCategoriesSet.has('acceptsIn') ? '1.5px solid #ffffff' : '2px solid #34d399',
                boxShadow: inboundCallsCount > 0 && activeCategoriesSet.has('acceptsIn') ? '0 0 6px #34d399, 0 0 2px #fff' : 'none',
                cursor: inboundCallsCount > 0 ? 'pointer' : 'default',
                pointerEvents: inboundCallsCount > 0 ? 'auto' : 'none',
              }}
            />
            <Handle
              id="target-default"
              type="target"
              position={Position.Left}
              className="flow-handle"
              isConnectable={false}
              style={{ top: '50%', opacity: 0, pointerEvents: 'none' }}
            />
            <Handle
              id="source-default"
              type="source"
              position={Position.Right}
              className="flow-handle"
              isConnectable={false}
              style={{ top: '50%', opacity: 0, pointerEvents: 'none' }}
            />
            <div
              className={`database-toggle-row ${activeCategoriesSet.has('acceptsIn') ? 'is-active' : ''}`}
              onClick={(e) => {
                e.stopPropagation();
                if (inboundCallsCount > 0 && onToggleCategory) {
                  onToggleCategory(graphNode.name, 'acceptsIn', graphNode.id, activeCategoriesSet.has('acceptsIn'));
                }
              }}
              title="Click to toggle connected services on diagram"
            >
              <span className="database-toggle-label" style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}>
                <LinkIcon size={11} /> Connected Services
              </span>
              <span className="database-count-badge">{inboundCallsCount}</span>
              <span className="database-diagram-status">
                {activeCategoriesSet.has('acceptsIn') ? 'Visible on diagram' : 'Click to show on diagram'}
              </span>
            </div>
          </div>

          <div className="database-services-list">
            {(comms?.acceptsIn || []).map((svc) => (
              <div
                key={svc.id}
                className="database-service-item"
                onClick={(e) => {
                  e.stopPropagation();
                  onFocusProject?.(svc.name);
                }}
                title={`Click to focus on ${svc.name}`}
              >
                <span className="database-service-icon"><ZapIcon size={11} /></span>
                <span className="database-service-name">{svc.name}</span>
                <span className="database-service-action" title="Focus service"><CrosshairIcon size={11} /></span>
              </div>
            ))}
            {(!comms?.acceptsIn || comms.acceptsIn.length === 0) && (
              <div className="database-services-empty">No other known services connect directly to this schema</div>
            )}
          </div>
        </div>
      )}

      {/* Expandable Bottom Extension for Topic */}
      {isCardExpanded && isTopic && (
        <div className="card-bottom-extension database-card-extension topic-card-extension">
          <div className="database-connections-header">
            <Handle
              id="target-events"
              type="target"
              position={Position.Left}
              className={`flow-handle typed-handle handle-messagesIn ${inboundEventsCount === 0 && messagesOutCount === 0 ? 'is-empty' : ''}`}
              isConnectable={false}
              onClick={(e) => {
                e.stopPropagation();
                if ((inboundEventsCount > 0 || messagesOutCount > 0) && onToggleCategory) {
                  const isActive = activeCategoriesSet.has('messagesIn') || activeCategoriesSet.has('messagesOut');
                  if (inboundEventsCount > 0) onToggleCategory(graphNode.name, 'messagesIn', graphNode.id, isActive);
                  if (messagesOutCount > 0) onToggleCategory(graphNode.name, 'messagesOut', graphNode.id, isActive);
                }
              }}
              title={
                inboundEventsCount + messagesOutCount > 0
                  ? `Connected Services (${inboundEventsCount + messagesOutCount}) — Click to toggle on diagram`
                  : 'No connected services'
              }
              style={{
                top: '50%',
                left: 0,
                backgroundColor: inboundEventsCount + messagesOutCount === 0 ? '#334155' : (activeCategoriesSet.has('messagesIn') || activeCategoriesSet.has('messagesOut')) ? '#fbbf24' : '#1c1c24',
                border: inboundEventsCount + messagesOutCount === 0 ? '1.5px solid #475569' : (activeCategoriesSet.has('messagesIn') || activeCategoriesSet.has('messagesOut')) ? '1.5px solid #ffffff' : '2px solid #fbbf24',
                boxShadow: (inboundEventsCount + messagesOutCount > 0) && (activeCategoriesSet.has('messagesIn') || activeCategoriesSet.has('messagesOut')) ? '0 0 6px #fbbf24, 0 0 2px #fff' : 'none',
                cursor: inboundEventsCount + messagesOutCount > 0 ? 'pointer' : 'default',
                pointerEvents: inboundEventsCount + messagesOutCount > 0 ? 'auto' : 'none',
              }}
            />
            <Handle
              id="target-default"
              type="target"
              position={Position.Left}
              className="flow-handle"
              isConnectable={false}
              style={{ top: '50%', opacity: 0, pointerEvents: 'none' }}
            />
            <Handle
              id="source-default"
              type="source"
              position={Position.Right}
              className="flow-handle"
              isConnectable={false}
              style={{ top: '50%', opacity: 0, pointerEvents: 'none' }}
            />
            <div
              className={`database-toggle-row ${(activeCategoriesSet.has('messagesIn') || activeCategoriesSet.has('messagesOut')) ? 'is-active' : ''}`}
              onClick={(e) => {
                e.stopPropagation();
                if ((inboundEventsCount > 0 || messagesOutCount > 0) && onToggleCategory) {
                  const isActive = activeCategoriesSet.has('messagesIn') || activeCategoriesSet.has('messagesOut');
                  if (inboundEventsCount > 0) onToggleCategory(graphNode.name, 'messagesIn', graphNode.id, isActive);
                  if (messagesOutCount > 0) onToggleCategory(graphNode.name, 'messagesOut', graphNode.id, isActive);
                }
              }}
              title="Click to toggle connected services on diagram"
            >
              <span className="database-toggle-label" style={{ color: '#fbbf24', display: 'inline-flex', alignItems: 'center', gap: 5 }}>
                <MailIcon size={12} /> Connected Services
              </span>
              <span className="database-count-badge" style={{ backgroundColor: 'rgba(251, 191, 36, 0.2)', color: '#fde68a', borderColor: 'rgba(251, 191, 36, 0.4)' }}>
                {inboundEventsCount + messagesOutCount}
              </span>
              <span className="database-diagram-status">
                {(activeCategoriesSet.has('messagesIn') || activeCategoriesSet.has('messagesOut')) ? 'Visible on diagram' : 'Click to show on diagram'}
              </span>
            </div>
          </div>

          <div className="database-services-list">
            {(comms?.messagesIn || []).map((svc) => (
              <div
                key={`pub-${svc.id}`}
                className="database-service-item"
                onClick={(e) => {
                  e.stopPropagation();
                  onFocusProject?.(svc.name);
                }}
                title={`Publisher: Click to focus on ${svc.name}`}
              >
                <span className="database-service-icon"><ArrowUpRightIcon size={11} /></span>
                <span className="database-service-name">{svc.name}</span>
                <span className="database-service-action" title="Focus service"><CrosshairIcon size={11} /></span>
              </div>
            ))}
            {(comms?.messagesOut || []).map((svc) => (
              <div
                key={`sub-${svc.id}`}
                className="database-service-item"
                onClick={(e) => {
                  e.stopPropagation();
                  onFocusProject?.(svc.name);
                }}
                title={`Subscriber: Click to focus on ${svc.name}`}
              >
                <span className="database-service-icon"><ArrowDownLeftIcon size={11} /></span>
                <span className="database-service-name">{svc.name}</span>
                <span className="database-service-action" title="Focus service"><CrosshairIcon size={11} /></span>
              </div>
            ))}
          </div>
        </div>
      )}

      {/* Bottom Side Hover Expansion Trigger */}
      {!isPackage && (
        <div
          className={`card-bottom-trigger ${isCardExpanded ? 'is-expanded' : ''}`}
          onClick={(e) => {
            e.stopPropagation();
            if (isDatabase && !isCardExpanded && onToggleCategory && !activeCategoriesSet.has('acceptsIn')) {
              onToggleCategory(graphNode.name, 'acceptsIn', graphNode.id, false);
            } else if (isTopic && !isCardExpanded && onToggleCategory) {
              if (!activeCategoriesSet.has('messagesIn') && inboundEventsCount > 0) {
                onToggleCategory(graphNode.name, 'messagesIn', graphNode.id, false);
              }
              if (!activeCategoriesSet.has('messagesOut') && messagesOutCount > 0) {
                onToggleCategory(graphNode.name, 'messagesOut', graphNode.id, false);
              }
            }
            if (onToggleExpand) {
              onToggleExpand(graphNode.name, graphNode.id);
            } else {
              setLocalExpanded((v) => !v);
            }
          }}
          title={isCardExpanded ? 'Click to collapse connection points' : 'Click to expand all connection points'}
        >
          <span className="trigger-arrow">
            {isCardExpanded ? <ChevronUpIcon size={12} /> : <ChevronDownIcon size={12} />}
          </span>
        </div>
      )}
    </div>
  );
});
