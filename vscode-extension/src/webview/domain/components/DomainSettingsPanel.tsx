import React, { useState } from 'react';
import {
  DomainLayoutName,
  EdgeCurveMode,
} from '../../components/DomainArchitectureView';
import { NodeContentMode, NodeSizingMode, NodeLabelMode } from '../types';
import { LAYOUT_DENSITY_PRESETS } from '../../layout/concentricLayout';
import {
  ChevronDownIcon,
  ChevronRightIcon,
  SlidersLayoutIcon,
  SparklesIcon,
  RefreshCwIcon,
  RotateCcwIcon,
  PaletteIcon,
  MaximizeFitIcon,
  GitBranchIcon,
  TagIcon,
  FileTextIcon,
  SearchIcon,
} from '../../components/Icons';
import { LayoutSelectorPair } from '../../components/LayoutSelectorPair';

export interface DomainSettingsPanelProps {
  layoutName: DomainLayoutName;
  onSetLayout?: (layoutName: DomainLayoutName) => void;
  airFactor?: number;
  orbitGapFactor?: number;
  onApplyDensityPreset?: (air: number, orbitGap: number) => void;
  autoRelayoutOnFilter: boolean;
  onSetAutoRelayout: (enabled: boolean) => void;
  onForceRelayout: () => void;

  nodeContentMode: NodeContentMode;
  nodeSizingMode: NodeSizingMode;
  edgeCurveMode: EdgeCurveMode;
  edgeLabelsOnHover: boolean;
  labelScale?: number;
  nodeLabelMode?: NodeLabelMode;
  curveFactor: number;
  wheelSensitivity: number;

  onSetNodeContentMode: (mode: NodeContentMode) => void;
  onSetNodeSizingMode: (mode: NodeSizingMode) => void;
  onSetEdgeCurveMode: (mode: EdgeCurveMode) => void;
  onSetEdgeLabelsOnHover: (onHover: boolean) => void;
  onSetLabelScale?: (scale: number) => void;
  onSetNodeLabelMode?: (mode: NodeLabelMode) => void;
  onSetCurveFactor: (factor: number) => void;
  onSetWheelSensitivity: (sens: number) => void;

  isMatrixMode?: boolean;
}

export const DomainSettingsPanel: React.FC<DomainSettingsPanelProps> = ({
  layoutName,
  onSetLayout,
  airFactor = 1.0,
  orbitGapFactor = 1.0,
  onApplyDensityPreset,
  autoRelayoutOnFilter,
  onSetAutoRelayout,
  onForceRelayout,
  nodeContentMode,
  nodeSizingMode,
  edgeCurveMode,
  edgeLabelsOnHover,
  labelScale = 1.0,
  nodeLabelMode = 'show',
  curveFactor,
  wheelSensitivity,
  onSetNodeContentMode,
  onSetNodeSizingMode,
  onSetEdgeCurveMode,
  onSetEdgeLabelsOnHover,
  onSetLabelScale,
  onSetNodeLabelMode,
  onSetCurveFactor,
  onSetWheelSensitivity,
  isMatrixMode = false,
}) => {
  const [collapsedSections, setCollapsedSections] = useState<Record<string, boolean>>({});

  const toggleSection = (id: string) => {
    setCollapsedSections((prev) => ({ ...prev, [id]: !prev[id] }));
  };

  if (isMatrixMode) {
    return (
      <div style={{ padding: '16px', textAlign: 'center', color: '#64748b', fontSize: '11px' }}>
        Settings are not available in Architecture Matrix view.
      </div>
    );
  }

  return (
    <div
      className="domain-settings-panel"
      style={{
        display: 'flex',
        flexDirection: 'column',
        flex: 1,
        minHeight: 0,
        overflowY: 'auto',
        background: 'var(--vscode-sideBar-background, #181818)',
        padding: '10px 12px',
        gap: '12px',
      }}
    >
      {/* 1. Layout & Geometry Settings (formerly under Orbits Gear) */}
      <div className="visibility-section">
        <div
          className="visibility-section-header"
          style={{ cursor: 'pointer', userSelect: 'none' }}
          onClick={() => toggleSection('geometry')}
        >
          <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
            {collapsedSections['geometry'] ? <ChevronRightIcon size={12} /> : <ChevronDownIcon size={12} />}
            <span className="visibility-section-title">Layout &amp; Spacing</span>
          </div>
          <span className="visibility-section-hint">Layout, density, auto-recalc</span>
        </div>

        {!collapsedSections['geometry'] && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: '8px', paddingTop: '4px' }}>
            {/* Graph Layout Selector */}
            {onSetLayout && (
              <div className="display-setting-row" title="Select diagram type and layout algorithm">
                <div className="setting-label-row">
                  <span className="setting-icon"><SlidersLayoutIcon size={12} /></span>
                  <span className="setting-name">Diagram &amp; Algorithm</span>
                </div>
                <div style={{ marginTop: '4px' }}>
                  <LayoutSelectorPair
                    layoutName={layoutName}
                    onChangeLayout={onSetLayout}
                    includeDomainSectors={true}
                    includeNetworkExtras={true}
                    stacked={true}
                  />
                </div>
              </div>
            )}

            {/* Display Density Presets (Compact / Balanced / Airy) */}
            {onApplyDensityPreset && (
              <div
                className="display-setting-row"
                title="Display density preset — fine-tune Air & Gap directly on the top toolbar"
              >
                <div className="setting-label-row">
                  <span className="setting-icon"><SparklesIcon size={12} /></span>
                  <span className="setting-name">Display Density</span>
                  <span className="visibility-section-hint" style={{ fontSize: 10 }}>
                    {`Air ${airFactor.toFixed(2)}× · Gap ${orbitGapFactor.toFixed(2)}×`}
                  </span>
                </div>
                <div className="settings-density-group" role="group" aria-label="Display density presets">
                  {LAYOUT_DENSITY_PRESETS.map((preset) => {
                    const isActive =
                      Math.abs(airFactor - preset.air) < 0.02 &&
                      Math.abs(orbitGapFactor - preset.orbitGap) < 0.02;
                    return (
                      <button
                        key={preset.id}
                        type="button"
                        className={`settings-density-btn${isActive ? ' active' : ''}`}
                        onClick={() => onApplyDensityPreset(preset.air, preset.orbitGap)}
                        title={`${preset.label} (Air ${preset.air.toFixed(2)}×, Orbit Gap ${preset.orbitGap.toFixed(2)}×)`}
                      >
                        {preset.label}
                      </button>
                    );
                  })}
                </div>
              </div>
            )}

            {/* Auto-recalc toggle & Re-layout button */}
            <div
              className="display-popover-actions"
              style={{
                paddingTop: '4px',
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'space-between',
              }}
            >
              <label
                className={`domain-hud-checkbox-label ${autoRelayoutOnFilter ? 'is-active' : ''}`}
                title={
                  autoRelayoutOnFilter
                    ? 'Auto-relayout enabled: layout automatically refits when entities are hidden'
                    : 'Auto-relayout disabled: nodes are hidden in place without moving remaining nodes'
                }
              >
                <input
                  type="checkbox"
                  className="domain-hud-checkbox"
                  checked={autoRelayoutOnFilter}
                  onChange={(e) => onSetAutoRelayout(e.target.checked)}
                />
                <span style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                  <RefreshCwIcon size={11} />
                  <span>Auto-recalc layout</span>
                </span>
              </label>
              <button
                type="button"
                className="domain-hud-btn"
                onClick={onForceRelayout}
                title="Recalculate layout immediately"
                style={{ padding: '2px 8px', fontSize: '11px', lineHeight: 1, display: 'inline-flex', alignItems: 'center', gap: 4 }}
              >
                <RotateCcwIcon size={11} />
                <span>Re-layout</span>
              </button>
            </div>
          </div>
        )}
      </div>

      {/* 2. Node & Edge Appearance Settings (formerly under Visibility Gear) */}
      <div className="visibility-section">
        <div
          className="visibility-section-header"
          style={{ cursor: 'pointer', userSelect: 'none' }}
          onClick={() => toggleSection('appearance')}
        >
          <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
            {collapsedSections['appearance'] ? <ChevronRightIcon size={12} /> : <ChevronDownIcon size={12} />}
            <span className="visibility-section-title">Appearance &amp; Styling</span>
          </div>
          <span className="visibility-section-hint">Node size, line curves, labels</span>
        </div>

        {!collapsedSections['appearance'] && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: '8px', paddingTop: '4px' }}>
            <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: '8px' }}>
              {/* Node Content Mode */}
              <div className="display-setting-row" title="Choose what is displayed inside each node shape">
                <div className="setting-label-row">
                  <span className="setting-icon"><PaletteIcon size={12} /></span>
                  <span className="setting-name">Node Content</span>
                </div>
                <select
                  value={nodeContentMode}
                  onChange={(e) => onSetNodeContentMode(e.target.value as NodeContentMode)}
                  title="Node Content: Clean Icon, Code Only, Icon + Code, or Icon + Metric"
                  className="domain-layout-dropdown"
                  style={{ width: '100%', marginTop: '3px' }}
                >
                  <option value="icon">Icon Only</option>
                  <option value="code">Code Only</option>
                  <option value="icon-code">Icon + Code</option>
                  <option value="metric">Icon + Metric</option>
                </select>
              </div>

              {/* Node Sizing Mode */}
              <div className="display-setting-row" title="Scale node size uniformly, by √Weight, or by degree">
                <div className="setting-label-row">
                  <span className="setting-icon"><MaximizeFitIcon size={12} /></span>
                  <span className="setting-name">Node Size</span>
                </div>
                <select
                  value={nodeSizingMode}
                  onChange={(e) => onSetNodeSizingMode(e.target.value as NodeSizingMode)}
                  title="Node Size: Uniform, √Weight (Files/Projects), or Connections (Degree)"
                  className="domain-layout-dropdown"
                  style={{ width: '100%', marginTop: '3px' }}
                >
                  <option value="uniform">Uniform</option>
                  <option value="sqrt-weight">√Weight</option>
                  <option value="degree">Degree</option>
                </select>
              </div>
            </div>

            <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: '8px' }}>
              {/* Edge Curve Mode */}
              <div className="display-setting-row" title="Line Style: Straight, Bezier curve, or Bypass Inner Orbits">
                <div className="setting-label-row">
                  <span className="setting-icon"><GitBranchIcon size={12} /></span>
                  <span className="setting-name">Line Style</span>
                </div>
                <select
                  value={edgeCurveMode}
                  onChange={(e) => onSetEdgeCurveMode(e.target.value as EdgeCurveMode)}
                  title="Line Style: Straight, Bezier curve, or Bypass Inner Orbits"
                  className="domain-layout-dropdown"
                  style={{ width: '100%', marginTop: '3px' }}
                >
                  <option value="bezier">Bezier</option>
                  <option value="straight">Straight</option>
                  <option value="avoid-inner">Bypass Orbits</option>
                </select>
              </div>

              {/* Edge Labels Visibility */}
              <div className="display-setting-row" title="Control when edge text labels are shown: always or only on hover">
                <div className="setting-label-row">
                  <span className="setting-icon"><TagIcon size={12} /></span>
                  <span className="setting-name">Edge Labels</span>
                </div>
                <select
                  value={edgeLabelsOnHover ? 'hover' : 'always'}
                  onChange={(e) => onSetEdgeLabelsOnHover(e.target.value === 'hover')}
                  title="Edge Labels visibility"
                  className="domain-layout-dropdown"
                  style={{ width: '100%', marginTop: '3px' }}
                >
                  <option value="always">Always Show</option>
                  <option value="hover">On Hover Only</option>
                </select>
              </div>
            </div>

            {/* Node Labels Visibility & Relative Font Scale */}
            {onSetNodeLabelMode && (
              <div className="display-setting-row" title="Control when node text labels are shown: always, on hover, or hidden">
                <div className="setting-label-row">
                  <span className="setting-icon"><FileTextIcon size={12} /></span>
                  <span className="setting-name">Node Labels</span>
                </div>
                <select
                  value={nodeLabelMode}
                  onChange={(e) => onSetNodeLabelMode(e.target.value as NodeLabelMode)}
                  title="Node Labels visibility"
                  className="domain-layout-dropdown"
                  style={{ width: '100%', marginTop: '3px' }}
                >
                  <option value="show">Show</option>
                  <option value="hover">Show on Hover</option>
                  <option value="hide">Hide</option>
                </select>
              </div>
            )}

            {onSetLabelScale && nodeLabelMode !== 'hide' && (
              <div className="display-setting-row" title="Scale label font size relative to icon size (1.00× = default)">
                <div className="setting-label-row">
                  <span className="setting-icon">Aa</span>
                  <span className="setting-name">Label Size (vs Icon)</span>
                  <span
                    className="domain-hud-value-badge"
                    onClick={() => onSetLabelScale(1.0)}
                    title="Click to reset label scale to 1.00×"
                  >
                    {labelScale.toFixed(2)}×
                  </span>
                </div>
                <div className="setting-slider-row">
                  <button
                    type="button"
                    className="domain-hud-step-btn"
                    onClick={() => onSetLabelScale(Math.max(0.5, +(labelScale - 0.1).toFixed(2)))}
                    title="Decrease label size"
                  >
                    −
                  </button>
                  <input
                    type="range"
                    min="0.5"
                    max="1.8"
                    step="0.05"
                    value={labelScale}
                    onChange={(e) => onSetLabelScale(parseFloat(e.target.value))}
                    className="domain-hud-slider"
                  />
                  <button
                    type="button"
                    className="domain-hud-step-btn"
                    onClick={() => onSetLabelScale(Math.min(1.8, +(labelScale + 0.1).toFixed(2)))}
                    title="Increase label size"
                  >
                    +
                  </button>
                </div>
              </div>
            )}

            {/* Line Curvature Control (when bezier) */}
            {edgeCurveMode === 'bezier' && (
              <div className="display-setting-row" title="Adjust edge curve intensity (0 = straight, 100 = full loop)">
                <div className="setting-label-row">
                  <span className="setting-icon"><SlidersLayoutIcon size={12} /></span>
                  <span className="setting-name">Line Curvature</span>
                  <span
                    className="domain-hud-value-badge"
                    onClick={() => onSetCurveFactor(35)}
                    title="Click to reset curve to 35"
                  >
                    {curveFactor}
                  </span>
                </div>
                <div className="setting-slider-row">
                  <button
                    type="button"
                    className="domain-hud-step-btn"
                    onClick={() => onSetCurveFactor(Math.max(0, curveFactor - 5))}
                    title="Decrease curvature"
                  >
                    −
                  </button>
                  <input
                    type="range"
                    min="0"
                    max="100"
                    step="5"
                    value={curveFactor}
                    onChange={(e) => onSetCurveFactor(parseInt(e.target.value, 10))}
                    className="domain-hud-slider"
                  />
                  <button
                    type="button"
                    className="domain-hud-step-btn"
                    onClick={() => onSetCurveFactor(Math.min(100, curveFactor + 5))}
                    title="Increase curvature"
                  >
                    +
                  </button>
                </div>
              </div>
            )}

            {/* Mouse Wheel Sensitivity */}
            <div className="display-setting-row" title="Adjust canvas zoom speed when using mouse wheel / trackpad">
              <div className="setting-label-row">
                <span className="setting-icon"><SearchIcon size={12} /></span>
                <span className="setting-name">Wheel Zoom Speed</span>
                <span
                  className="domain-hud-value-badge"
                  onClick={() => onSetWheelSensitivity(1.0)}
                  title="Click to reset wheel sensitivity to 1.0x"
                >
                  {wheelSensitivity.toFixed(1)}x
                </span>
              </div>
              <div className="setting-slider-row">
                <button
                  type="button"
                  className="domain-hud-step-btn"
                  onClick={() => onSetWheelSensitivity(Math.max(0.5, +(wheelSensitivity - 0.2).toFixed(1)))}
                  title="Decrease zoom sensitivity"
                >
                  −
                </button>
                <input
                  type="range"
                  min="0.5"
                  max="3.0"
                  step="0.1"
                  value={wheelSensitivity}
                  onChange={(e) => onSetWheelSensitivity(parseFloat(e.target.value))}
                  className="domain-hud-slider"
                />
                <button
                  type="button"
                  className="domain-hud-step-btn"
                  onClick={() => onSetWheelSensitivity(Math.min(3.0, +(wheelSensitivity + 0.2).toFixed(1)))}
                  title="Increase zoom sensitivity"
                >
                  +
                </button>
              </div>
            </div>
          </div>
        )}
      </div>
    </div>
  );
};
