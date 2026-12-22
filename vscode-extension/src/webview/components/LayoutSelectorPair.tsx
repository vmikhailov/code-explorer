import React, { useRef } from 'react';
import type { DomainLayoutName } from '../domain/types';
import {
  DiagramTypeId,
  diagramTypeForLayout,
  getDiagramTypeOptions,
  getAlgorithmOptionsForDiagramType,
  isConcentricAlgorithm,
  isNetworkAlgorithm,
} from '../layout/layoutCatalog';
import {
  ConcentricOrbitIcon,
  Orbit3DIcon,
  SwimlanesIcon,
  NetworkGraphIcon,
  FlowchartIcon,
  SlidersLayoutIcon,
} from './Icons';

export interface MermaidEngineOption {
  id: string;
  label: string;
}

export interface LayoutSelectorPairProps {
  layoutName: DomainLayoutName;
  onChangeLayout: (next: DomainLayoutName) => void;
  allowedLayouts?: ReadonlyArray<{ id: DomainLayoutName; label?: string }>;
  includeDomainSectors?: boolean;
  includeNetworkExtras?: boolean;
  /** Optional Mermaid layout engine dropdown rendered in the Algorithm slot when Diagram Type is Mermaid. */
  mermaidEngine?: string;
  mermaidEngineOptions?: ReadonlyArray<MermaidEngineOption>;
  onChangeMermaidEngine?: (engine: string) => void;
  /** Stacked full-width rendering for Inspector Settings panel vs compact inline toolbar rendering. */
  stacked?: boolean;
}

function renderDiagramTypeIcon(type: DiagramTypeId, size = 13) {
  switch (type) {
    case 'orbital-3d':
      return <Orbit3DIcon size={size} />;
    case 'swimlanes':
      return <SwimlanesIcon size={size} />;
    case 'network':
      return <NetworkGraphIcon size={size} />;
    case 'mermaid':
      return <FlowchartIcon size={size} />;
    case 'concentric':
    default:
      return <ConcentricOrbitIcon size={size} />;
  }
}

export const LayoutSelectorPair: React.FC<LayoutSelectorPairProps> = ({
  layoutName,
  onChangeLayout,
  allowedLayouts,
  includeDomainSectors = false,
  includeNetworkExtras = false,
  mermaidEngine,
  mermaidEngineOptions,
  onChangeMermaidEngine,
  stacked = false,
}) => {
  const activeDiagramType = diagramTypeForLayout(layoutName);
  const lastConcentricRef = useRef<DomainLayoutName>(
    isConcentricAlgorithm(layoutName) ? layoutName : 'concentric'
  );
  const lastNetworkRef = useRef<DomainLayoutName>(
    isNetworkAlgorithm(layoutName) ? layoutName : 'dagre'
  );

  if (isConcentricAlgorithm(layoutName)) {
    lastConcentricRef.current = layoutName;
  } else if (isNetworkAlgorithm(layoutName)) {
    lastNetworkRef.current = layoutName;
  }

  const diagramTypes = getDiagramTypeOptions(allowedLayouts, includeNetworkExtras);
  const algorithmOptions = getAlgorithmOptionsForDiagramType(activeDiagramType, {
    includeDomainSectors,
    includeNetworkExtras,
    allowedLayouts,
  });

  const handleDiagramTypeChange = (nextType: DiagramTypeId) => {
    if (nextType === 'concentric') {
      const opts = getAlgorithmOptionsForDiagramType('concentric', {
        includeDomainSectors,
        includeNetworkExtras,
        allowedLayouts,
      });
      const preferred = opts.some((o) => o.id === lastConcentricRef.current)
        ? lastConcentricRef.current
        : opts[0]?.id ?? 'concentric';
      onChangeLayout(preferred);
    } else if (nextType === 'network') {
      const opts = getAlgorithmOptionsForDiagramType('network', {
        includeDomainSectors,
        includeNetworkExtras,
        allowedLayouts,
      });
      const preferred = opts.some((o) => o.id === lastNetworkRef.current)
        ? lastNetworkRef.current
        : opts[0]?.id ?? 'dagre';
      onChangeLayout(preferred);
    } else {
      onChangeLayout(nextType as DomainLayoutName);
    }
  };

  const showMermaidEngine =
    activeDiagramType === 'mermaid' &&
    mermaidEngine !== undefined &&
    mermaidEngineOptions &&
    mermaidEngineOptions.length > 0 &&
    onChangeMermaidEngine;

  const wrapperStyle: React.CSSProperties = stacked
    ? { display: 'flex', flexDirection: 'column', gap: 6, width: '100%' }
    : { display: 'inline-flex', alignItems: 'center', gap: 6 };

  const selectWrapStyle: React.CSSProperties = stacked
    ? {
        display: 'flex',
        alignItems: 'center',
        gap: 6,
        width: '100%',
      }
    : {
        display: 'inline-flex',
        alignItems: 'center',
        gap: 5,
      };

  const iconStyle: React.CSSProperties = {
    color: 'var(--vscode-descriptionForeground, #94a3b8)',
    opacity: 0.9,
  };

  return (
    <div className="domain-hud-layout-pair" style={wrapperStyle}>
      {/* 1. Diagram Type Selector */}
      <div className="domain-hud-layout-select" style={selectWrapStyle} title="Diagram Type">
        <span style={{ display: 'inline-flex', alignItems: 'center', ...iconStyle }}>
          {renderDiagramTypeIcon(activeDiagramType, 13)}
        </span>
        <select
          value={activeDiagramType}
          onChange={(e) => handleDiagramTypeChange(e.target.value as DiagramTypeId)}
          className="domain-layout-dropdown"
          aria-label="Diagram Type"
          title="Diagram Type"
          style={stacked ? { flex: 1 } : undefined}
        >
          {diagramTypes.map((opt) => (
            <option key={opt.id} value={opt.id}>
              {opt.label}
            </option>
          ))}
        </select>
      </div>

      {/* 2. Contextual Layout Algorithm Selector (right next to Diagram Type) */}
      {algorithmOptions.length > 0 && (
        <div className="domain-hud-layout-select" style={selectWrapStyle} title="Layout Algorithm">
          <span style={{ display: 'inline-flex', alignItems: 'center', ...iconStyle }}>
            <SlidersLayoutIcon size={13} />
          </span>
          <select
            value={layoutName}
            onChange={(e) => onChangeLayout(e.target.value as DomainLayoutName)}
            className="domain-layout-dropdown"
            aria-label="Layout Algorithm"
            title="Layout Algorithm"
            style={stacked ? { flex: 1 } : undefined}
          >
            {algorithmOptions.map((opt) => (
              <option key={opt.id} value={opt.id}>
                {opt.label}
              </option>
            ))}
          </select>
        </div>
      )}

      {showMermaidEngine && (
        <div className="domain-hud-layout-select" style={selectWrapStyle} title="Mermaid Layout Engine">
          <span style={{ display: 'inline-flex', alignItems: 'center', ...iconStyle }}>
            <SlidersLayoutIcon size={13} />
          </span>
          <select
            value={mermaidEngine}
            onChange={(e) => onChangeMermaidEngine(e.target.value)}
            className="domain-layout-dropdown"
            aria-label="Mermaid Layout Engine"
            title="Mermaid Layout Engine"
            style={stacked ? { flex: 1 } : undefined}
          >
            {mermaidEngineOptions.map((opt) => (
              <option key={opt.id} value={opt.id}>
                {opt.label}
              </option>
            ))}
          </select>
        </div>
      )}
    </div>
  );
};
