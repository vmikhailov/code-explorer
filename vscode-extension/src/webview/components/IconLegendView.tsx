import React, { useMemo, useState, useCallback } from 'react';
import {
  ENTITY_ICON_SPECS,
  EntityBadgeSpec,
  HEXAGON_OUTER_PATH,
} from '../domain/iconRegistry';
import { getNodeBadgeSvgDataUri } from '../domain/entityBadges';
import { getVsCodeApi } from '../vscodeApi';

export type IconLegendPreviewMode = 'icon' | 'icon-code' | 'group';

interface LegendSection {
  id: string;
  shortLabel: string;
  title: string;
  subtitle: string;
  kinds: string[];
}

export const ICON_LEGEND_SECTIONS: readonly LegendSection[] = [
  {
    id: 'L5',
    shortLabel: 'L5 Logical & Clusters',
    title: 'Layer 5 — Logical Domains & Clusters',
    subtitle: 'High-level domains, bounded contexts, and collapsed cluster containers',
    kinds: ['Domain', 'BoundedContext', 'Cluster', 'Group'],
  },
  {
    id: 'L4-workloads',
    shortLabel: 'L4 Workloads & Modules',
    title: 'Layer 4 — Runtime Workloads, Modules & Contracts',
    subtitle: 'Circular single entities: runnable services, apps, workers, libraries, modules, and API contracts',
    kinds: [
      'Service',
      'Workload',
      'App',
      'Worker',
      'CliTool',
      'Module',
      'Library',
      'TestSuite',
      'Endpoint',
      'Job',
      'Policy',
    ],
  },
  {
    id: 'L4-infra',
    shortLabel: 'L4 Data & Infra',
    title: 'Layer 4 — Data, Messaging & External Infrastructure',
    subtitle: 'Rounded squares: databases, schemas, tables, queues, caches, external APIs, and cloud resources',
    kinds: [
      'Database',
      'DbSchema',
      'Table',
      'Procedure',
      'Query',
      'DataSet',
      'Cache',
      'Transaction',
      'Topic',
      'Message',
      'ExternalService',
      'Cloud',
      'CloudResource',
    ],
  },
  {
    id: 'L3',
    shortLabel: 'L3 Code & Syntax',
    title: 'Layer 3 — Code & Syntax Symbols',
    subtitle: 'Cool indigo & blue palette — visually separated from red Service nodes',
    kinds: [
      'Type',
      'Interface',
      'Enum',
      'Struct',
      'Function',
      'Member',
      'Scope',
      'Parameter',
      'CallArgument',
      'CallLiteral',
    ],
  },
  {
    id: 'L2-L1',
    shortLabel: 'L2 & L1 Project / Files',
    title: 'Layer 2 & Layer 1 — Project Boundaries & Physical Filesystem',
    subtitle: 'Manifests, entry points, packages, folders, source files, Git metadata, and fallback',
    kinds: ['Project', 'EntryPoint', 'Package', 'Folder', 'File', 'GitSettings', 'Unknown'],
  },
];

const ALL_LAYER_FILTER = 'ALL';

interface LivePreviewBadgeProps {
  spec: EntityBadgeSpec;
  size: number;
  mode: IconLegendPreviewMode;
  count?: number;
}

const LivePreviewBadge: React.FC<LivePreviewBadgeProps> = ({ spec, size, mode, count = 12 }) => {
  const isGroup = mode === 'group';
  const effectiveShape = isGroup ? 'round-hexagon' : spec.shape;

  if (effectiveShape === 'round-hexagon') {
    const svgUri = getNodeBadgeSvgDataUri(spec.kind, {
      isGroup,
      count: isGroup ? count : undefined,
      contentMode: mode === 'icon-code' ? 'icon-code' : 'icon',
    });
    const borderColor = isGroup ? '#cbd5e1' : spec.borderColor;
    const strokeW = size <= 28 ? 3.5 : 3;
    return (
      <span
        title={`${spec.label} (${spec.code})`}
        style={{
          position: 'relative',
          width: size,
          height: size,
          display: 'inline-flex',
          alignItems: 'center',
          justifyContent: 'center',
          flexShrink: 0,
          filter: isGroup ? `drop-shadow(0 0 6px ${spec.bgColor}88)` : undefined,
        }}
      >
        <svg viewBox="0 0 74 64" width={size} height={size} style={{ display: 'block' }}>
          <path d={HEXAGON_OUTER_PATH} fill={spec.bgColor} stroke={borderColor} strokeWidth={strokeW} />
        </svg>
        <img
          src={svgUri}
          alt={spec.label}
          width={size}
          height={size}
          style={{ position: 'absolute', inset: 0, width: '100%', height: '100%', objectFit: 'contain', pointerEvents: 'none' }}
        />
      </span>
    );
  }

  const svgUri = getNodeBadgeSvgDataUri(spec.kind, {
    isGroup: false,
    contentMode: mode === 'icon-code' ? 'icon-code' : 'icon',
  });
  const borderRadius = effectiveShape === 'round-rectangle' ? Math.max(5, Math.round(size * 0.22)) : '50%';
  const borderWidth = size <= 24 ? 1.5 : 2;

  return (
    <span
      title={`${spec.label} (${spec.code})`}
      style={{
        width: size,
        height: size,
        borderRadius,
        backgroundColor: spec.bgColor,
        border: `${borderWidth}px solid ${spec.borderColor}`,
        display: 'inline-flex',
        alignItems: 'center',
        justifyContent: 'center',
        flexShrink: 0,
        boxSizing: 'border-box',
        overflow: 'hidden',
      }}
    >
      <img
        src={svgUri}
        alt={spec.label}
        width={size}
        height={size}
        style={{ display: 'block', width: '100%', height: '100%', pointerEvents: 'none' }}
      />
    </span>
  );
};

export interface IconLegendViewProps {
  onOpenOntologyMap?: () => void;
}

/**
 * Interactive Visual Reference & Help view showing every canonical node icon, color,
 * and semantic shape across Layers L1–L5 directly from `ENTITY_ICON_SPECS`.
 */
export const IconLegendView: React.FC<IconLegendViewProps> = ({ onOpenOntologyMap }) => {
  const [size, setSize] = useState<number>(48);
  const [mode, setMode] = useState<IconLegendPreviewMode>('icon');
  const [activeLayer, setActiveLayer] = useState<string>(ALL_LAYER_FILTER);
  const [searchQuery, setSearchQuery] = useState<string>('');
  const [copiedLabel, setCopiedLabel] = useState<string | null>(null);

  const totalCount = useMemo(
    () => ICON_LEGEND_SECTIONS.reduce((acc, s) => acc + s.kinds.filter((k) => Boolean(ENTITY_ICON_SPECS[k])).length, 0),
    []
  );

  const filteredSections = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return ICON_LEGEND_SECTIONS
      .filter((s) => activeLayer === ALL_LAYER_FILTER || s.id === activeLayer)
      .map((s) => {
        const specs = s.kinds
          .map((k) => ENTITY_ICON_SPECS[k])
          .filter((spec): spec is EntityBadgeSpec => Boolean(spec))
          .filter((spec) => {
            if (!q) return true;
            return (
              spec.kind.toLowerCase().includes(q) ||
              spec.code.toLowerCase().includes(q) ||
              spec.label.toLowerCase().includes(q) ||
              spec.shape.toLowerCase().includes(q)
            );
          });
        return { section: s, specs };
      })
      .filter((entry) => entry.specs.length > 0);
  }, [activeLayer, searchQuery]);

  const matchedCount = useMemo(
    () => filteredSections.reduce((acc, s) => acc + s.specs.length, 0),
    [filteredSections]
  );

  const handleCopyKind = useCallback((kind: string) => {
    const text = `:${kind}`;
    const vscodeApi = getVsCodeApi();
    if (vscodeApi) {
      vscodeApi.postMessage({ type: 'COPY_TO_CLIPBOARD', text });
    } else if (typeof navigator !== 'undefined' && navigator.clipboard) {
      navigator.clipboard.writeText(text).catch(() => {});
    }
    setCopiedLabel(text);
    setTimeout(() => {
      setCopiedLabel((prev) => (prev === text ? null : prev));
    }, 1500);
  }, []);

  const grammarCards = useMemo<
    Array<{
      title: string;
      shapeTag: string;
      highlight: boolean;
      samples: Array<{ spec: EntityBadgeSpec; mode: IconLegendPreviewMode; count?: number }>;
      desc: string;
    }>
  >(
    () => [
      {
        title: 'Circle',
        shapeTag: 'ellipse',
        highlight: false,
        samples: [
          { spec: ENTITY_ICON_SPECS.Service, mode: 'icon' as const },
          { spec: ENTITY_ICON_SPECS.App, mode: 'icon' as const },
          { spec: ENTITY_ICON_SPECS.Type, mode: 'icon' as const },
          { spec: ENTITY_ICON_SPECS.Module, mode: 'icon' as const },
        ],
        desc: 'Single executable, code, or logical entities (Service, App, Worker, Class, Function, Module, Library, Domain). Red 3D cube is reserved exclusively for Service; Class uses indigo { ◆ }.',
      },
      {
        title: 'Rounded Square',
        shapeTag: 'round-rectangle',
        highlight: false,
        samples: [
          { spec: ENTITY_ICON_SPECS.Database, mode: 'icon' as const },
          { spec: ENTITY_ICON_SPECS.Topic, mode: 'icon' as const },
          { spec: ENTITY_ICON_SPECS.ExternalService, mode: 'icon' as const },
          { spec: ENTITY_ICON_SPECS.Folder, mode: 'icon' as const },
        ],
        desc: 'Single stateful stores, brokers, external boundaries, and physical files (Database, Table, Topic, ExternalService, Cloud, Cache, Folder, Source File).',
      },
      {
        title: 'Rounded Hexagon',
        shapeTag: 'round-hexagon',
        highlight: true,
        samples: [
          { spec: ENTITY_ICON_SPECS.Group, mode: 'group' as const, count: 21 },
          { spec: ENTITY_ICON_SPECS.Topic, mode: 'group' as const, count: 13 },
          { spec: ENTITY_ICON_SPECS.Library, mode: 'group' as const, count: 7 },
          { spec: ENTITY_ICON_SPECS.Database, mode: 'group' as const, count: 12 },
        ],
        desc: 'Collapsed clusters and grouped containers of any kind. Flat-top hexagon silhouette with bright double border, dashed inner contour, soft ambient halo, and high-contrast ×N count pill.',
      },
    ],
    []
  );

  return (
    <div
      style={{
        height: '100%',
        overflowY: 'auto',
        background: '#0b101b',
        color: '#f1f5f9',
        padding: '22px 24px 36px',
        boxSizing: 'border-box',
        fontFamily: 'system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif',
      }}
    >
      <div style={{ maxWidth: 1180, margin: '0 auto', display: 'flex', flexDirection: 'column', gap: 18 }}>
        {/* Header & Interactive Controls */}
        <header
          style={{
            display: 'flex',
            flexWrap: 'wrap',
            alignItems: 'flex-end',
            justifyContent: 'space-between',
            gap: 14,
            paddingBottom: 14,
            borderBottom: '1px solid rgba(148, 163, 184, 0.2)',
          }}
        >
          <div>
            <div
              style={{
                fontSize: 11,
                fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Consolas, monospace',
                textTransform: 'uppercase',
                letterSpacing: '0.08em',
                color: '#94a3b8',
              }}
            >
              CodeExplorer · Visual Help &amp; Icon Legend
            </div>
            <h1 style={{ margin: '4px 0 0', fontSize: 20, fontWeight: 650, letterSpacing: '-0.01em' }}>
              Global Icon &amp; Shape Reference (Layers L1–L5)
            </h1>
            <p style={{ margin: '5px 0 0', fontSize: 12.5, color: '#94a3b8', maxWidth: 660 }}>
              Shared visual grammar across Architecture Map, Project Map, Clustered View, Ontology Explorer, and Inspector. Click any card to copy its Cypher label.
            </p>
          </div>

          <div style={{ display: 'flex', flexWrap: 'wrap', alignItems: 'center', gap: 8 }}>
            <label
              style={{
                display: 'inline-flex',
                alignItems: 'center',
                gap: 6,
                background: '#111827',
                border: '1px solid rgba(148, 163, 184, 0.22)',
                borderRadius: 8,
                padding: '5px 10px',
                fontSize: 12,
                color: '#94a3b8',
              }}
            >
              <span>Search</span>
              <input
                type="search"
                value={searchQuery}
                onChange={(e) => setSearchQuery(e.target.value)}
                placeholder="Kind, code, label..."
                style={{
                  background: 'transparent',
                  border: 'none',
                  color: '#f1f5f9',
                  fontSize: 12,
                  width: 145,
                  outline: 'none',
                  fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Consolas, monospace',
                }}
              />
            </label>

            <label
              style={{
                display: 'inline-flex',
                alignItems: 'center',
                gap: 6,
                background: '#111827',
                border: '1px solid rgba(148, 163, 184, 0.22)',
                borderRadius: 8,
                padding: '5px 10px',
                fontSize: 12,
                color: '#94a3b8',
              }}
            >
              <span>Size</span>
              <select
                value={size}
                onChange={(e) => setSize(Number(e.target.value))}
                style={{
                  background: '#111827',
                  border: 'none',
                  color: '#f1f5f9',
                  fontSize: 12,
                  outline: 'none',
                  fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Consolas, monospace',
                }}
              >
                <option value={24}>24px (Inspector)</option>
                <option value={36}>36px (Compact)</option>
                <option value={48}>48px (Graph)</option>
                <option value={64}>64px (Large)</option>
              </select>
            </label>

            <label
              style={{
                display: 'inline-flex',
                alignItems: 'center',
                gap: 6,
                background: '#111827',
                border: '1px solid rgba(148, 163, 184, 0.22)',
                borderRadius: 8,
                padding: '5px 10px',
                fontSize: 12,
                color: '#94a3b8',
              }}
            >
              <span>Mode</span>
              <select
                value={mode}
                onChange={(e) => setMode(e.target.value as IconLegendPreviewMode)}
                style={{
                  background: '#111827',
                  border: 'none',
                  color: '#f1f5f9',
                  fontSize: 12,
                  outline: 'none',
                  fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Consolas, monospace',
                }}
              >
                <option value="icon">Icon Only</option>
                <option value="icon-code">Icon + Code</option>
                <option value="group">Cluster (×12)</option>
              </select>
            </label>

            {onOpenOntologyMap && (
              <button
                type="button"
                onClick={onOpenOntologyMap}
                style={{
                  background: 'rgba(56, 189, 248, 0.14)',
                  border: '1px solid rgba(56, 189, 248, 0.45)',
                  color: '#e0f2fe',
                  borderRadius: 8,
                  padding: '6px 10px',
                  fontSize: 12,
                  fontWeight: 600,
                  cursor: 'pointer',
                }}
              >
                Open Ontology Map →
              </button>
            )}
          </div>
        </header>

        {/* Three-Shape Visual Grammar */}
        <section
          style={{
            background: '#111827',
            border: '1px solid rgba(148, 163, 184, 0.2)',
            borderRadius: 12,
            padding: '16px 18px',
            display: 'flex',
            flexDirection: 'column',
            gap: 12,
          }}
        >
          <div
            style={{
              display: 'flex',
              flexWrap: 'wrap',
              justifyContent: 'space-between',
              alignItems: 'baseline',
              gap: 8,
              paddingBottom: 8,
              borderBottom: '1px solid rgba(148, 163, 184, 0.16)',
            }}
          >
            <h2 style={{ margin: 0, fontSize: 12.5, fontWeight: 700, textTransform: 'uppercase', letterSpacing: '0.05em' }}>
              1. Three-Shape Visual Grammar
            </h2>
            <span style={{ fontSize: 11.5, color: '#94a3b8' }}>
              Shape encodes architectural role and cardinality at a glance
            </span>
          </div>

          <div
            style={{
              display: 'grid',
              gridTemplateColumns: 'repeat(auto-fit, minmax(260px, 1fr))',
              gap: 12,
            }}
          >
            {grammarCards.map((card) => (
              <div
                key={card.shapeTag}
                style={{
                  background: card.highlight
                    ? 'linear-gradient(135deg, rgba(79, 70, 229, 0.14), rgba(13, 20, 36, 0.94))'
                    : '#0d1424',
                  border: card.highlight
                    ? '1px solid rgba(165, 180, 252, 0.45)'
                    : '1px solid rgba(148, 163, 184, 0.18)',
                  borderRadius: 10,
                  padding: 13,
                  display: 'flex',
                  flexDirection: 'column',
                  gap: 10,
                }}
              >
                <div style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 13, fontWeight: 650 }}>
                  <span>{card.title}</span>
                  <span
                    style={{
                      fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Consolas, monospace',
                      fontSize: 10,
                      padding: '2px 6px',
                      borderRadius: 4,
                      background: 'rgba(148, 163, 184, 0.16)',
                      color: '#cbd5e1',
                    }}
                  >
                    {card.shapeTag}
                  </span>
                </div>
                <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
                  {card.samples.map((s) => (
                    <LivePreviewBadge
                      key={`${card.shapeTag}-${s.spec.kind}`}
                      spec={s.spec}
                      size={card.highlight ? 48 : 42}
                      mode={s.mode}
                      count={s.count}
                    />
                  ))}
                </div>
                <p style={{ margin: 0, fontSize: 11.5, color: '#94a3b8', lineHeight: 1.45 }}>{card.desc}</p>
              </div>
            ))}
          </div>
        </section>

        {/* Layer Filter Pills */}
        <div style={{ display: 'flex', flexWrap: 'wrap', alignItems: 'center', justifyContent: 'space-between', gap: 10 }}>
          <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6 }}>
            <button
              type="button"
              onClick={() => setActiveLayer(ALL_LAYER_FILTER)}
              style={{
                background: activeLayer === ALL_LAYER_FILTER ? 'rgba(56, 189, 248, 0.15)' : '#111827',
                border:
                  activeLayer === ALL_LAYER_FILTER
                    ? '1px solid rgba(56, 189, 248, 0.55)'
                    : '1px solid rgba(148, 163, 184, 0.2)',
                color: activeLayer === ALL_LAYER_FILTER ? '#e0f2fe' : '#94a3b8',
                fontSize: 11.5,
                fontWeight: 500,
                padding: '5px 10px',
                borderRadius: 999,
                cursor: 'pointer',
              }}
            >
              All Layers ({totalCount})
            </button>
            {ICON_LEGEND_SECTIONS.map((sec) => {
              const active = activeLayer === sec.id;
              return (
                <button
                  key={sec.id}
                  type="button"
                  onClick={() => setActiveLayer(sec.id)}
                  style={{
                    background: active ? 'rgba(56, 189, 248, 0.15)' : '#111827',
                    border: active ? '1px solid rgba(56, 189, 248, 0.55)' : '1px solid rgba(148, 163, 184, 0.2)',
                    color: active ? '#e0f2fe' : '#94a3b8',
                    fontSize: 11.5,
                    fontWeight: 500,
                    padding: '5px 10px',
                    borderRadius: 999,
                    cursor: 'pointer',
                  }}
                >
                  {sec.shortLabel} ({sec.kinds.length})
                </button>
              );
            })}
          </div>

          <div style={{ fontSize: 11.5, color: '#94a3b8' }}>
            {copiedLabel ? (
              <span style={{ color: '#34d399', fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Consolas, monospace' }}>
                Copied {copiedLabel}
              </span>
            ) : (
              `Showing ${matchedCount} of ${totalCount} canonical entity badges`
            )}
          </div>
        </div>

        {/* Full 5-Layer Icon Matrix */}
        {filteredSections.length === 0 ? (
          <div
            style={{
              background: '#111827',
              border: '1px solid rgba(148, 163, 184, 0.2)',
              borderRadius: 12,
              padding: 32,
              textAlign: 'center',
              color: '#94a3b8',
              fontSize: 13,
            }}
          >
            No entity badges match your search query.
          </div>
        ) : (
          filteredSections.map(({ section, specs }) => (
            <section
              key={section.id}
              style={{
                background: '#111827',
                border: '1px solid rgba(148, 163, 184, 0.2)',
                borderRadius: 12,
                padding: '16px 18px',
                display: 'flex',
                flexDirection: 'column',
                gap: 12,
              }}
            >
              <div
                style={{
                  display: 'flex',
                  flexWrap: 'wrap',
                  justifyContent: 'space-between',
                  alignItems: 'baseline',
                  gap: 8,
                  paddingBottom: 8,
                  borderBottom: '1px solid rgba(148, 163, 184, 0.16)',
                }}
              >
                <h2 style={{ margin: 0, fontSize: 12.5, fontWeight: 700, textTransform: 'uppercase', letterSpacing: '0.05em' }}>
                  {section.title}
                </h2>
                <span style={{ fontSize: 11.5, color: '#94a3b8' }}>{section.subtitle}</span>
              </div>

              <div
                style={{
                  display: 'grid',
                  gridTemplateColumns: 'repeat(auto-fill, minmax(150px, 1fr))',
                  gap: 10,
                }}
              >
                {specs.map((spec) => (
                  <button
                    key={spec.kind}
                    type="button"
                    onClick={() => handleCopyKind(spec.kind)}
                    title={`Click to copy :${spec.kind} (${spec.bgColor})`}
                    style={{
                      background: '#0d1424',
                      border: '1px solid rgba(148, 163, 184, 0.18)',
                      borderRadius: 10,
                      padding: '12px 10px',
                      display: 'flex',
                      flexDirection: 'column',
                      alignItems: 'center',
                      textAlign: 'center',
                      gap: 8,
                      color: '#f1f5f9',
                      cursor: 'pointer',
                    }}
                  >
                    <LivePreviewBadge spec={spec} size={size} mode={mode} />
                    <div>
                      <div style={{ fontSize: 12, fontWeight: 600, lineHeight: 1.25 }}>{spec.label}</div>
                      <div
                        style={{
                          fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Consolas, monospace',
                          fontSize: 10.5,
                          color: '#94a3b8',
                          marginTop: 2,
                        }}
                      >
                        :{spec.kind} · {spec.code}
                      </div>
                      <div
                        style={{
                          display: 'inline-flex',
                          alignItems: 'center',
                          gap: 5,
                          fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Consolas, monospace',
                          fontSize: 10,
                          color: '#64748b',
                          marginTop: 2,
                        }}
                      >
                        <span
                          style={{
                            width: 8,
                            height: 8,
                            borderRadius: 2,
                            backgroundColor: spec.bgColor,
                            display: 'inline-block',
                          }}
                        />
                        <span>{spec.bgColor}</span>
                      </div>
                    </div>
                  </button>
                ))}
              </div>
            </section>
          ))
        )}
      </div>
    </div>
  );
};
