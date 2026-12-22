import React, { useMemo } from 'react';
import { ViewMode } from '../commands';
import {
  GlobeIcon,
  PuzzleIcon,
  LandmarkIcon,
  GitBranchIcon,
  DnaIcon,
  PaletteIcon,
  SettingsIcon,
  RefreshCwIcon,
  SparklesIcon,
  CpuIcon,
  FlaskIcon,
  MaximizeFitIcon,
  FolderOpenIcon,
  ChevronLeftIcon,
  ChevronRightIcon,
} from './Icons';

export interface ToolbarProps {
  viewMode: ViewMode;
  allProjects: string[];
  projectPaths?: Record<string, string>;
  selectedProject: string;
  onSelectProject: (project: string) => void;
  connectionStatus?: 'connecting' | 'connected' | 'reconnecting' | 'disconnected' | 'error';
  onFitView?: () => void;
  onRefresh: () => void;
  cypherQuery: string;
  onCypherQueryChange: (query: string) => void;
  onRunCypher: () => void;
  showTests: boolean;
  onToggleShowTests: () => void;
  canGoBack: boolean;
  canGoForward: boolean;
  onGoBack: () => void;
  onGoForward: () => void;
  undoDescription?: string | null;
  redoDescription?: string | null;
  groupLayers: boolean;
  onToggleGroupLayers: () => void;
  isScanning?: boolean;
  scanProgress?: { phase: string; stage?: string; percentage: number; currentFile?: string; totalFiles?: number; processedFiles?: number } | null;
  onTriggerScan?: (clear?: boolean) => void;
  graphStats?: { totalNodes: number; totalEdges: number; serverVersion?: string } | null;
  onTriggerIntent?: () => void;
  onManageModel?: () => void;
  onSwitchViewMode?: (mode: ViewMode) => void;
}

export const Toolbar: React.FC<ToolbarProps> = ({
  viewMode,
  allProjects,
  projectPaths,
  selectedProject,
  onSelectProject,
  connectionStatus,
  onFitView,
  onRefresh,
  cypherQuery,
  onCypherQueryChange,
  onRunCypher,
  showTests,
  onToggleShowTests,
  canGoBack,
  canGoForward,
  onGoBack,
  onGoForward,
  undoDescription,
  redoDescription,
  groupLayers,
  onToggleGroupLayers,
  isScanning,
  scanProgress,
  onTriggerScan,
  graphStats,
  onTriggerIntent,
  onManageModel,
  onSwitchViewMode,
}) => {
  const uniqueProjects = useMemo(() => {
    const seen = new Set<string>();
    const result: string[] = [];
    for (const p of allProjects) {
      const lower = p.toLowerCase();
      if (!seen.has(lower)) {
        seen.add(lower);
        result.push(p);
      }
    }
    return result;
  }, [allProjects]);

  const getProjectFolder = (projectName: string): string => {
    let rawPath =
      projectPaths?.[projectName] ||
      projectPaths?.[projectName.toLowerCase()] ||
      '';

    if (!rawPath) {
      return 'Projects';
    }

    // Normalize slashes and trim outer slashes
    rawPath = rawPath.replace(/\\/g, '/').replace(/^\/+|\/+$/g, '');
    const parts = rawPath.split('/').filter(Boolean);

    // If last component contains a file extension (e.g. .csproj, package.json), remove it
    if (parts.length > 1 && (parts[parts.length - 1].includes('.') || parts[parts.length - 1].endsWith('proj'))) {
      parts.pop();
    }

    // If last folder matches the project name, take its parent directory
    if (parts.length > 1 && parts[parts.length - 1].toLowerCase() === projectName.toLowerCase()) {
      parts.pop();
    }

    return parts.length > 0 ? parts.join('/') : 'Root';
  };

  const groupedProjects = useMemo(() => {
    const groups = new Map<string, string[]>();

    for (const p of uniqueProjects) {
      const folder = getProjectFolder(p);
      const list = groups.get(folder) || [];
      list.push(p);
      groups.set(folder, list);
    }

    const sortedFolders = Array.from(groups.keys()).sort((a, b) => {
      if (a === 'Root') return -1;
      if (b === 'Root') return 1;
      return a.localeCompare(b);
    });

    return sortedFolders.map((folder) => ({
      folder,
      projects: (groups.get(folder) || []).sort((a, b) => a.localeCompare(b)),
    }));
  }, [uniqueProjects, projectPaths]);

  return (
    <header className="toolbar">
      {/* History Navigation (Back / Forward) */}
      <div className="history-nav-group">
        <button
          className="history-nav-btn"
          disabled={!canGoBack}
          onClick={onGoBack}
          title={
            canGoBack
              ? `Back: ${undoDescription || 'action'} (Ctrl+Z / Alt+Left)`
              : 'Nothing to go back (Alt+Left)'
          }
        >
          <ChevronLeftIcon size={13} />
        </button>
        <button
          className="history-nav-btn forward"
          disabled={!canGoForward}
          onClick={onGoForward}
          title={
            canGoForward
              ? `Forward: ${redoDescription || 'action'} (Ctrl+Y / Alt+Right)`
              : 'Nothing to go forward (Alt+Right)'
          }
        >
          <ChevronRightIcon size={13} />
        </button>
      </div>

      {/* View Title Badge */}
      <div className="view-mode-title-badge">
        <span className="view-mode-badge-text" style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
          {viewMode === 'semantic' && <><GlobeIcon size={14} /><span>Architecture Map</span></>}
          {viewMode === 'contexts' && <><PuzzleIcon size={14} /><span>Bounded Context Map</span></>}
          {viewMode === 'layers' && <><LandmarkIcon size={14} /><span>Architecture Tiers</span></>}
          {viewMode === 'flow' && <><GitBranchIcon size={14} /><span>Project Flow</span></>}
          {viewMode === 'ontology' && <><DnaIcon size={14} /><span>Ontology Map</span></>}
          {viewMode === 'icon-legend' && <><PaletteIcon size={14} /><span>Icon &amp; Shape Legend</span></>}
          {viewMode === 'settings' && <><SettingsIcon size={14} /><span>Settings &amp; AI Models</span></>}
        </span>
      </div>

      {/* Dynamic Controls based on Mode */}
      <div className="toolbar-controls">

        {viewMode === 'c1' && (
          <div className="c1-controls button-group">
            <button onClick={onRefresh} title="Reload C1 system context" className="ctrl-btn icon-btn">
              <span className="btn-icon"><RefreshCwIcon size={13} /></span>
              <span className="btn-text">Refresh</span>
            </button>
          </div>
        )}

        {viewMode === 'semantic' && (
          <div className="semantic-controls button-group">
            <button onClick={onRefresh} title="Reload semantic architecture" className="ctrl-btn icon-btn">
              <span className="btn-icon"><RefreshCwIcon size={13} /></span>
              <span className="btn-text">Refresh</span>
            </button>
          </div>
        )}

        {viewMode === 'contexts' && (
          <div className="contexts-controls button-group">
            {onTriggerIntent && (
              <button
                onClick={onTriggerIntent}
                title="Distill architectural intents with local SLM"
                className="ctrl-btn icon-btn highlight"
              >
                <span className="btn-icon"><SparklesIcon size={13} /></span>
                <span className="btn-text">Distill Intents</span>
              </button>
            )}
            {onManageModel && (
              <button
                onClick={onManageModel}
                title="Manage local AI intent model"
                className="ctrl-btn icon-btn"
              >
                <span className="btn-icon"><CpuIcon size={13} /></span>
                <span className="btn-text">AI Model</span>
              </button>
            )}
            <button onClick={onRefresh} title="Reload Bounded Contexts" className="ctrl-btn icon-btn">
              <span className="btn-icon"><RefreshCwIcon size={13} /></span>
              <span className="btn-text">Refresh</span>
            </button>
          </div>
        )}

        {viewMode === 'layers' && (
          <div className="layers-controls button-group">
            <button
              className={`test-toggle-btn ctrl-btn icon-btn ${showTests ? 'active' : ''}`}
              onClick={onToggleShowTests}
              title={showTests ? 'Hide test projects' : 'Show test projects'}
            >
              <span className="btn-icon"><FlaskIcon size={13} /></span>
              <span className="btn-text">{showTests ? 'Hide Tests' : 'Show Tests'}</span>
            </button>
            <button onClick={onRefresh} title="Reload Architecture Tiers" className="ctrl-btn icon-btn">
              <span className="btn-icon"><RefreshCwIcon size={13} /></span>
              <span className="btn-text">Refresh</span>
            </button>
          </div>
        )}

        {viewMode === 'flow' && (
          <div className="flow-controls">
            <label className="project-dropdown-label" title="Target Project for Flow Analysis">
              <span className="label-text">Target:</span>
              <select
                className="project-dropdown-select"
                value={selectedProject}
                onChange={(e) => onSelectProject(e.target.value)}
              >
                {uniqueProjects.length === 0 && <option value="">Loading projects...</option>}
                {groupedProjects.length <= 1 && (groupedProjects[0]?.folder === 'Root' || groupedProjects[0]?.folder === 'Projects') ? (
                  groupedProjects[0]?.projects.map((p) => (
                    <option key={p} value={p}>
                      {p}
                    </option>
                  ))
                ) : (
                  groupedProjects.map((group) => (
                    <optgroup key={group.folder} label={group.folder}>
                      {group.projects.map((p) => (
                        <option key={p} value={p}>
                          {p}
                        </option>
                      ))}
                    </optgroup>
                  ))
                )}
              </select>
            </label>

            <div className="button-group">
              {onFitView && (
                <button onClick={onFitView} title="Fit diagram to viewport" className="ctrl-btn icon-btn">
                  <span className="btn-icon"><MaximizeFitIcon size={13} /></span>
                  <span className="btn-text">Fit</span>
                </button>
              )}
              <button onClick={onRefresh} title="Reload project dependencies" className="ctrl-btn icon-btn">
                <span className="btn-icon"><RefreshCwIcon size={13} /></span>
                <span className="btn-text">Refresh</span>
              </button>
            </div>
          </div>
        )}

        {viewMode === 'full' && (
          <div className="search-box">
            <button
              className={`group-layers-btn ctrl-btn icon-btn ${groupLayers ? 'active' : ''}`}
              onClick={onToggleGroupLayers}
              title={groupLayers ? 'Disable layer grouping (show flat graph)' : 'Group projects into system layers'}
            >
              <span className="btn-icon"><FolderOpenIcon size={13} /></span>
              <span className="btn-text">{groupLayers ? 'Ungroup' : 'Group'}</span>
            </button>
            <input
              type="text"
              placeholder="Search or Cypher: MATCH (n)..."
              spellCheck={false}
              value={cypherQuery}
              onChange={(e) => onCypherQueryChange(e.target.value)}
              onKeyDown={(e) => e.key === 'Enter' && onRunCypher()}
            />
            <button onClick={onRunCypher} title="Execute query" className="ctrl-btn run-btn">
              Run
            </button>
            <div className="button-group">
              <button onClick={onRefresh} title="Reload full architecture" className="ctrl-btn icon-btn">
                <span className="btn-icon"><RefreshCwIcon size={13} /></span>
                <span className="btn-text">Refresh</span>
              </button>
            </div>
          </div>
        )}
      </div>
    </header>
  );
};
