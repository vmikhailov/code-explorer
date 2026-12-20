import React, { useState, useEffect, useMemo, useCallback } from 'react';
import { getVsCodeApi } from '../vscodeApi';
import type { AiSettings, ModelDescriptor } from './SettingsView';
import {
  groupModelsByReasoningEffort,
  resolveBestEffortVariant,
  type ReasoningEffortKey,
} from '../domain/modelEffortGrouping';

export interface DomainEntryDto {
  id: string;
  name: string;
  displayName: string;
  description: string;
  icon?: string;
  codicon?: string;
  color?: string;
  projects: string[];
  paths?: string[];
}

export interface DomainsFileDto {
  version?: number;
  generatedAtUtc?: string;
  model?: string;
  domains: DomainEntryDto[];
  overrides: Record<string, string>;
}

export interface SkeletonProjectDto {
  name: string;
  path?: string;
  kind?: string;
  role?: string;
  language?: string;
  framework?: string;
  isTest?: boolean;
  isLibrary?: boolean;
  endpoints?: string[];
  databases?: string[];
}

export interface SkeletonClusterDto {
  name: string;
  unitCount: number;
  members: string[];
}

export interface SkeletonFolderDto {
  path: string;
  fileCount: number;
}

export interface WorkspaceSkeletonDto {
  workspaceName: string;
  isMonolith: boolean;
  projects: SkeletonProjectDto[];
  topologicalClusters: SkeletonClusterDto[];
  sourceFolders: SkeletonFolderDto[];
}

export interface DomainIdentifierViewProps {
  onOpenSettings: () => void;
  onOpenArchitectureMap: () => void;
}

interface ModelOption {
  key: string;
  label: string;
  rawName: string;
  group: 'builtin' | 'endpoint';
  provider: 'builtin' | 'openai';
  modelId: string;
  vendor: string;
  endpoint?: string;
  apiKey?: string;
}

const DOMAIN_COLORS = [
  '#4f46e5',
  '#0284c7',
  '#059669',
  '#d97706',
  '#7c3aed',
  '#db2777',
  '#2563eb',
  '#0d9488',
  '#ea580c',
];

const CODICON_OPTIONS: Array<{ id: string; glyph: string; label: string }> = [
  { id: 'symbol-namespace', glyph: '◈', label: 'Domain' },
  { id: 'credit-card', glyph: '💳', label: 'Billing' },
  { id: 'database', glyph: '🗄', label: 'Data / Storage' },
  { id: 'server-process', glyph: '⚙', label: 'Backend / Core' },
  { id: 'browser', glyph: '🖥', label: 'Frontend / UI' },
  { id: 'shield', glyph: '🛡', label: 'Auth / Security' },
  { id: 'cloud', glyph: '☁', label: 'Cloud / Infra' },
  { id: 'plug', glyph: '🔌', label: 'Integrations' },
  { id: 'layers', glyph: '☰', label: 'Platform' },
  { id: 'terminal', glyph: '❯_', label: 'CLI / Tooling' },
  { id: 'pulse', glyph: '⚡', label: 'Analytics / Events' },
  { id: 'globe', glyph: '🌐', label: 'Public / Edge' },
];

function codiconGlyph(codicon?: string, fallbackIcon?: string): string {
  if (fallbackIcon) return fallbackIcon;
  const hit = CODICON_OPTIONS.find((c) => c.id === codicon);
  return hit ? hit.glyph : '◈';
}

export const DomainIdentifierView: React.FC<DomainIdentifierViewProps> = ({
  onOpenSettings,
  onOpenArchitectureMap,
}) => {
  const vscode = useMemo(() => getVsCodeApi(), []);

  const [isLoadingInit, setIsLoadingInit] = useState<boolean>(true);
  const [skeleton, setSkeleton] = useState<WorkspaceSkeletonDto | null>(null);
  const [payloadJson, setPayloadJson] = useState<string>('');
  const [fullPromptText, setFullPromptText] = useState<string>('');
  const [payloadKb, setPayloadKb] = useState<string>('0.0');

  const [savedConfig, setSavedConfig] = useState<DomainsFileDto>({ domains: [], overrides: {} });
  const [workingDomains, setWorkingDomains] = useState<DomainEntryDto[]>([]);
  const [workingModelLabel, setWorkingModelLabel] = useState<string | undefined>(undefined);
  const [isDirty, setIsDirty] = useState<boolean>(false);
  const [isAiDraft, setIsAiDraft] = useState<boolean>(false);
  const [isSaving, setIsSaving] = useState<boolean>(false);
  const [saveToast, setSaveToast] = useState<string | null>(null);

  const [aiSettings, setAiSettings] = useState<AiSettings | null>(null);
  const [builtinModels, setBuiltinModels] = useState<ModelDescriptor[]>([]);
  const [externalModels, setExternalModels] = useState<ModelDescriptor[]>([]);
  const [selectedModelKey, setSelectedModelKey] = useState<string>('');
  const [customHint, setCustomHint] = useState<string>('');
  const [showPayloadPreview, setShowPayloadPreview] = useState<boolean>(false);

  // Live run state
  const [isRunning, setIsRunning] = useState<boolean>(false);
  const [runStage, setRunStage] = useState<'idle' | 'prompt_built' | 'calling_llm' | 'validating' | 'done' | 'error' | 'cancelled'>('idle');
  const [runMessage, setRunMessage] = useState<string>('');
  const [runError, setRunError] = useState<string | null>(null);
  const [rawModelOutput, setRawModelOutput] = useState<string>('');
  const [showRawOutput, setShowRawOutput] = useState<boolean>(false);
  const [elapsedMs, setElapsedMs] = useState<number>(0);

  const requestInit = useCallback(() => {
    setIsLoadingInit(true);
    vscode?.postMessage({ type: 'DOMAIN_ID_INIT' });
  }, [vscode]);

  useEffect(() => {
    requestInit();
  }, [requestInit]);

  // Live elapsed timer while LLM call is running
  useEffect(() => {
    if (!isRunning) return;
    const t0 = Date.now();
    setElapsedMs(0);
    const id = window.setInterval(() => {
      setElapsedMs(Date.now() - t0);
    }, 150);
    return () => window.clearInterval(id);
  }, [isRunning]);

  // Build unified model choices
  const modelOptions = useMemo<ModelOption[]>(() => {
    const opts: ModelOption[] = [];
    for (const m of builtinModels) {
      const hasVendorInName = m.name.toLowerCase().includes(m.vendor.toLowerCase());
      opts.push({
        key: `builtin:${m.id}`,
        label: hasVendorInName ? m.name : `${m.name} (${m.vendor})`,
        rawName: m.name,
        group: 'builtin',
        provider: 'builtin',
        modelId: m.id,
        vendor: m.vendor,
      });
    }
    if (aiSettings?.provider === 'openai' && aiSettings.endpoint) {
      const configuredId = aiSettings.model || externalModels[0]?.id || 'default';
      opts.push({
        key: `openai:${configuredId}`,
        label: `${configuredId} (Endpoint: ${aiSettings.endpoint})`,
        rawName: configuredId,
        group: 'endpoint',
        provider: 'openai',
        modelId: configuredId,
        vendor: `Endpoint: ${aiSettings.endpoint}`,
        endpoint: aiSettings.endpoint,
        apiKey: aiSettings.apiKey,
      });
    }
    for (const ext of externalModels) {
      const k = `openai:${ext.id}`;
      if (!opts.some((o) => o.key === k)) {
        opts.push({
          key: k,
          label: `${ext.name} (${ext.description || 'External Endpoint'})`,
          rawName: ext.name,
          group: 'endpoint',
          provider: 'openai',
          modelId: ext.id,
          vendor: ext.description || ext.vendor,
          endpoint: aiSettings?.endpoint,
          apiKey: aiSettings?.apiKey,
        });
      }
    }
    return opts;
  }, [builtinModels, externalModels, aiSettings]);

  const modelFamilies = useMemo(
    () => groupModelsByReasoningEffort(modelOptions),
    [modelOptions]
  );

  const activeSelection = useMemo(() => {
    for (const fam of modelFamilies) {
      const hit = fam.variants.find((v) => v.key === selectedModelKey);
      if (hit) {
        return { family: fam, variant: hit };
      }
    }
    if (modelFamilies.length > 0) {
      const firstFam = modelFamilies[0];
      return { family: firstFam, variant: resolveBestEffortVariant(firstFam) };
    }
    return null;
  }, [modelFamilies, selectedModelKey]);

  const handleFamilyChange = (nextFamilyKey: string) => {
    const targetFam = modelFamilies.find((f) => f.familyKey === nextFamilyKey);
    if (!targetFam) return;
    const prevEffort: ReasoningEffortKey | undefined = activeSelection?.variant.effort;
    const chosenVariant = resolveBestEffortVariant(targetFam, prevEffort);
    setSelectedModelKey(chosenVariant.key);
  };

  const handleEffortChange = (nextVariantKey: string) => {
    setSelectedModelKey(nextVariantKey);
  };

  // Keep selectedModelKey defaulted to user's preferred model or first available
  useEffect(() => {
    if (modelOptions.length === 0) {
      setSelectedModelKey('');
      return;
    }
    if (selectedModelKey && modelOptions.some((o) => o.key === selectedModelKey)) {
      return;
    }
    if (aiSettings?.provider === 'openai' && aiSettings.model) {
      const hit = modelOptions.find((o) => o.provider === 'openai' && o.modelId === aiSettings.model);
      if (hit) {
        setSelectedModelKey(hit.key);
        return;
      }
    }
    if (aiSettings?.model) {
      const hit = modelOptions.find((o) => o.modelId === aiSettings.model);
      if (hit) {
        setSelectedModelKey(hit.key);
        return;
      }
    }
    setSelectedModelKey(modelOptions[0].key);
  }, [modelOptions, aiSettings, selectedModelKey]);

  useEffect(() => {
    const onMessage = (event: MessageEvent) => {
      const msg = event.data;
      if (!msg || typeof msg !== 'object') return;

      switch (msg.type) {
        case 'DOMAIN_ID_STATE': {
          setIsLoadingInit(false);
          setSkeleton(msg.skeleton || null);
          setPayloadJson(msg.payloadJson || '');
          setFullPromptText(msg.fullPromptText || '');
          setPayloadKb(msg.payloadKb || '0.0');
          const incomingSaved: DomainsFileDto = msg.savedConfig || { domains: [], overrides: {} };
          setSavedConfig(incomingSaved);
          setWorkingDomains(incomingSaved.domains || []);
          setWorkingModelLabel(incomingSaved.model);
          setIsDirty(false);
          setIsAiDraft(false);
          if (msg.aiSettings) setAiSettings(msg.aiSettings);
          if (Array.isArray(msg.builtinModels)) setBuiltinModels(msg.builtinModels);
          if (Array.isArray(msg.externalModels)) setExternalModels(msg.externalModels);
          break;
        }

        case 'DOMAIN_ID_PROGRESS': {
          setRunStage(msg.stage || 'calling_llm');
          setRunMessage(msg.message || '');
          break;
        }

        case 'DOMAIN_ID_RESULT': {
          setIsRunning(false);
          if (msg.cancelled) {
            setRunStage('cancelled');
            setRunMessage('Identification cancelled by user.');
            return;
          }
          if (msg.error) {
            setRunStage('error');
            setRunMessage('');
            setRunError(msg.error);
            if (msg.rawResponse) setRawModelOutput(msg.rawResponse);
            return;
          }
          const draft: DomainsFileDto = msg.draftConfig;
          setRunStage('done');
          setElapsedMs(msg.elapsedMs || elapsedMs);
          setRawModelOutput(msg.rawResponse || '');
          setRunError(null);
          if (draft && Array.isArray(draft.domains)) {
            setWorkingDomains(draft.domains);
            setWorkingModelLabel(draft.model);
            setIsDirty(true);
            setIsAiDraft(true);
            setRunMessage(
              `Identified ${draft.domains.length} domains in ${((msg.elapsedMs || 0) / 1000).toFixed(1)}s. Review below and click Save.`
            );
          }
          break;
        }

        case 'DOMAIN_ID_SAVED': {
          setIsSaving(false);
          const updated: DomainsFileDto = msg.savedConfig || { domains: workingDomains, overrides: {} };
          setSavedConfig(updated);
          setWorkingDomains(updated.domains || []);
          setWorkingModelLabel(updated.model);
          setIsDirty(false);
          setIsAiDraft(false);
          setSaveToast(`Saved ${updated.domains.length} domains to .ce/domains.json`);
          window.setTimeout(() => setSaveToast(null), 3500);
          break;
        }
      }
    };

    window.addEventListener('message', onMessage);
    return () => window.removeEventListener('message', onMessage);
  }, [elapsedMs, workingDomains]);

  const nonTestProjects = useMemo(
    () => (skeleton?.projects || []).filter((p) => !p.isTest),
    [skeleton]
  );

  const projectMetaMap = useMemo(() => {
    const m = new Map<string, SkeletonProjectDto>();
    for (const p of skeleton?.projects || []) {
      m.set(p.name.toLowerCase(), p);
    }
    return m;
  }, [skeleton]);

  const totalEndpoints = useMemo(
    () => nonTestProjects.reduce((acc, p) => acc + (p.endpoints?.length || 0), 0),
    [nonTestProjects]
  );
  const totalDatabases = useMemo(
    () => nonTestProjects.reduce((acc, p) => acc + (p.databases?.length || 0), 0),
    [nonTestProjects]
  );

  const isMonolith = Boolean(skeleton?.isMonolith);

  const unassignedUnits = useMemo(() => {
    if (!skeleton) return [];
    if (isMonolith && skeleton.sourceFolders.length > 0) {
      const assignedPaths = new Set<string>();
      for (const d of workingDomains) {
        for (const p of d.paths || []) assignedPaths.add(p.toLowerCase());
      }
      return skeleton.sourceFolders
        .map((f) => f.path)
        .filter((p) => !assignedPaths.has(p.toLowerCase()));
    }
    const assignedProjs = new Set<string>();
    for (const d of workingDomains) {
      for (const p of d.projects || []) assignedProjs.add(p.toLowerCase());
    }
    return nonTestProjects
      .map((p) => p.name)
      .filter((name) => !assignedProjs.has(name.toLowerCase()));
  }, [skeleton, isMonolith, workingDomains, nonTestProjects]);

  const handleRunAi = () => {
    const chosen = modelOptions.find((o) => o.key === selectedModelKey);
    if (!chosen) return;
    setIsRunning(true);
    setRunError(null);
    setRawModelOutput('');
    setRunStage('prompt_built');
    setRunMessage('Starting domain identification...');

    vscode?.postMessage({
      type: 'DOMAIN_ID_RUN',
      customHint,
      modelLabel: `${chosen.vendor}/${chosen.modelId}`,
      overrideSettings: {
        provider: chosen.provider,
        model: chosen.modelId,
        ...(chosen.endpoint ? { endpoint: chosen.endpoint } : {}),
        ...(chosen.apiKey ? { apiKey: chosen.apiKey } : {}),
      },
    });
  };

  const handleCancelAi = () => {
    vscode?.postMessage({ type: 'DOMAIN_ID_CANCEL' });
  };

  const handleSaveDomains = () => {
    setIsSaving(true);
    vscode?.postMessage({
      type: 'DOMAIN_ID_SAVE',
      domains: workingDomains,
      model: workingModelLabel,
    });
  };

  const handleRevert = () => {
    setWorkingDomains(savedConfig.domains || []);
    setWorkingModelLabel(savedConfig.model);
    setIsDirty(false);
    setIsAiDraft(false);
  };

  const handleAddDomain = () => {
    const idx = workingDomains.length + 1;
    const next: DomainEntryDto = {
      id: `domain:custom-${Date.now()}`,
      name: `Domain${idx}`,
      displayName: `New Domain ${idx}`,
      description: '',
      codicon: 'symbol-namespace',
      color: DOMAIN_COLORS[(idx - 1) % DOMAIN_COLORS.length],
      projects: [],
      paths: [],
    };
    setWorkingDomains([...workingDomains, next]);
    setIsDirty(true);
  };

  const updateDomainField = (idx: number, patch: Partial<DomainEntryDto>) => {
    setWorkingDomains((prev) => prev.map((d, i) => (i === idx ? { ...d, ...patch } : d)));
    setIsDirty(true);
  };

  const removeDomain = (idx: number) => {
    setWorkingDomains((prev) => prev.filter((_, i) => i !== idx));
    setIsDirty(true);
  };

  const removeUnitFromDomain = (domIdx: number, unit: string, isPath: boolean) => {
    setWorkingDomains((prev) =>
      prev.map((d, i) => {
        if (i !== domIdx) return d;
        return isPath
          ? { ...d, paths: (d.paths || []).filter((p) => p !== unit) }
          : { ...d, projects: (d.projects || []).filter((p) => p !== unit) };
      })
    );
    setIsDirty(true);
  };

  const assignUnitToDomain = (domIdx: number, unit: string, asPath: boolean) => {
    if (!unit || domIdx < 0) return;
    setWorkingDomains((prev) =>
      prev.map((d, i) => {
        const cleanedProjs = (d.projects || []).filter((p) => p.toLowerCase() !== unit.toLowerCase());
        const cleanedPaths = (d.paths || []).filter((p) => p.toLowerCase() !== unit.toLowerCase());
        if (i !== domIdx) {
          return { ...d, projects: cleanedProjs, paths: cleanedPaths };
        }
        return asPath
          ? { ...d, projects: cleanedProjs, paths: [...cleanedPaths, unit] }
          : { ...d, projects: [...cleanedProjs, unit], paths: cleanedPaths };
      })
    );
    setIsDirty(true);
  };

  const copyText = (text: string) => {
    vscode?.postMessage({ type: 'COPY_TO_CLIPBOARD', text });
  };

  return (
    <div
      style={{
        display: 'flex',
        flexDirection: 'column',
        height: '100%',
        width: '100%',
        overflowY: 'auto',
        padding: '22px 28px 36px',
        backgroundColor: 'var(--vscode-editor-background, #1e1e1e)',
        color: 'var(--vscode-editor-foreground, #cccccc)',
        fontFamily: 'var(--vscode-font-family, system-ui, sans-serif)',
        boxSizing: 'border-box',
        gap: '18px',
      }}
    >
      {/* Top Studio Header */}
      <header
        style={{
          display: 'flex',
          flexWrap: 'wrap',
          justifyContent: 'space-between',
          alignItems: 'flex-start',
          gap: '12px',
          paddingBottom: '14px',
          borderBottom: '1px solid var(--vscode-panel-border, #333)',
        }}
      >
        <div>
          <div style={{ display: 'flex', alignItems: 'center', gap: '10px' }}>
            <h2 style={{ margin: 0, fontSize: '1.3rem', fontWeight: 600, color: 'var(--vscode-foreground, #fff)' }}>
              ✨ Identify Business Domains
            </h2>
            <span
              style={{
                fontSize: '0.75rem',
                padding: '2px 8px',
                borderRadius: '99px',
                fontWeight: 600,
                backgroundColor:
                  savedConfig.domains.length > 0
                    ? 'rgba(46, 160, 67, 0.2)'
                    : 'rgba(210, 153, 34, 0.2)',
                color: savedConfig.domains.length > 0 ? '#73c991' : '#cca700',
                border:
                  savedConfig.domains.length > 0
                    ? '1px solid rgba(46, 160, 67, 0.45)'
                    : '1px solid rgba(210, 153, 34, 0.45)',
              }}
            >
              {savedConfig.domains.length > 0
                ? `✓ Saved: ${savedConfig.domains.length} domains (.ce/domains.json)`
                : '● Not identified yet'}
            </span>
          </div>
          <p style={{ margin: '5px 0 0', fontSize: '0.86rem', opacity: 0.82 }}>
            Connects your AI model directly to <b>CodeExplorer MCP</b> (<code>ce mcp</code>) so the agent explores architecture, clusters, contracts, and Cypher queries on demand (<b>0 JSON dump, 0 source lines</b>) and saves <code>.ce/domains.json</code>.
          </p>
        </div>

        <div style={{ display: 'flex', alignItems: 'center', gap: '8px', flexWrap: 'wrap' }}>
          <button
            type="button"
            onClick={() => vscode?.postMessage({ type: 'DOMAIN_ID_OPEN_FILE' })}
            style={secondaryBtnStyle}
            title="Open .ce/domains.json directly in VS Code editor"
          >
            📄 .ce/domains.json
          </button>
          {savedConfig.domains.length > 0 && (
            <button
              type="button"
              onClick={onOpenArchitectureMap}
              style={secondaryBtnStyle}
              title="Open visual Architecture Map using these domains"
            >
              🗺 Open Architecture Map
            </button>
          )}
        </div>
      </header>

      {/* Step 1 & Step 2 Side-by-Side Cards */}
      <div
        style={{
          display: 'grid',
          gridTemplateColumns: 'repeat(auto-fit, minmax(340px, 1fr))',
          gap: '16px',
        }}
      >
        {/* CARD 1: CodeExplorer MCP Graph Context */}
        <section style={cardStyle}>
          <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: '10px' }}>
            <div style={{ fontWeight: 600, fontSize: '0.94rem', color: 'var(--vscode-foreground, #fff)' }}>
              1. CodeExplorer MCP Graph Context
            </div>
            <span
              style={{
                fontSize: '0.73rem',
                padding: '2px 7px',
                borderRadius: '4px',
                backgroundColor: 'rgba(55, 148, 255, 0.16)',
                color: '#75beff',
                fontWeight: 600,
              }}
            >
              {isMonolith ? 'Monolith Mode' : 'Multi-Project Mode'} · Live MCP · {payloadKb} KB prompt
            </span>
          </div>

          {isLoadingInit ? (
            <div style={{ fontSize: '0.85rem', opacity: 0.75, padding: '12px 0' }}>
              Reading architecture metadata from CodeExplorer server...
            </div>
          ) : (
            <>
              <div style={{ display: 'grid', gridTemplateColumns: 'repeat(3, 1fr)', gap: '8px', marginBottom: '12px' }}>
                <div style={statBoxStyle}>
                  <div style={{ fontSize: '1.15rem', fontWeight: 700, color: 'var(--vscode-foreground, #fff)' }}>
                    {isMonolith && (skeleton?.sourceFolders.length || 0) > 0
                      ? skeleton?.sourceFolders.length
                      : nonTestProjects.length}
                  </div>
                  <div style={{ fontSize: '0.74rem', opacity: 0.75 }}>
                    {isMonolith && (skeleton?.sourceFolders.length || 0) > 0 ? 'Source Folders' : 'Projects / Services'}
                  </div>
                </div>
                <div style={statBoxStyle}>
                  <div style={{ fontSize: '1.15rem', fontWeight: 700, color: 'var(--vscode-foreground, #fff)' }}>
                    {skeleton?.topologicalClusters.length || 0}
                  </div>
                  <div style={{ fontSize: '0.74rem', opacity: 0.75 }}>Call-Graph Clusters</div>
                </div>
                <div style={statBoxStyle}>
                  <div style={{ fontSize: '1.15rem', fontWeight: 700, color: 'var(--vscode-foreground, #fff)' }}>
                    {totalEndpoints} / {totalDatabases}
                  </div>
                  <div style={{ fontSize: '0.74rem', opacity: 0.75 }}>APIs / Databases</div>
                </div>
              </div>

              <div style={{ fontSize: '0.78rem', opacity: 0.8, marginBottom: '6px' }}>
                Attached read-only CodeExplorer MCP tools:
              </div>
              <div
                style={{
                  display: 'flex',
                  flexWrap: 'wrap',
                  gap: '5px',
                  marginBottom: '10px',
                }}
              >
                {[
                  'get_architecture_map',
                  'get_workspace_clusters',
                  'get_service_contracts',
                  'get_project_dependencies',
                  'execute_custom_read_cypher',
                  'get_taxonomy',
                ].map((tool) => (
                  <span key={tool} style={{ ...miniChipStyle, borderColor: 'rgba(55, 148, 255, 0.35)', color: '#75beff' }}>
                    ⚙ {tool}
                  </span>
                ))}
              </div>

              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: '8px' }}>
                <button
                  type="button"
                  onClick={() => setShowPayloadPreview((v) => !v)}
                  style={{ ...linkBtnStyle }}
                >
                  {showPayloadPreview ? '▾ Hide Agent Mission Prompt' : '▸ Inspect Exact Agent Mission Prompt'}
                </button>
                <div style={{ display: 'flex', gap: '6px' }}>
                  <button type="button" onClick={() => copyText(fullPromptText)} style={tinyBtnStyle}>
                    Copy Prompt
                  </button>
                </div>
              </div>

              {showPayloadPreview && (
                <pre
                  style={{
                    marginTop: '8px',
                    maxHeight: '210px',
                    overflow: 'auto',
                    padding: '10px',
                    borderRadius: '4px',
                    fontSize: '0.75rem',
                    lineHeight: 1.4,
                    backgroundColor: 'var(--vscode-editor-background, #161616)',
                    border: '1px solid var(--vscode-panel-border, #333)',
                    whiteSpace: 'pre-wrap',
                  }}
                >
                  {fullPromptText}
                </pre>
              )}
            </>
          )}
        </section>

        {/* CARD 2: AI Model Selection, Hint & Live Execution Pipeline */}
        <section style={cardStyle}>
          <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: '10px' }}>
            <div style={{ fontWeight: 600, fontSize: '0.94rem', color: 'var(--vscode-foreground, #fff)' }}>
              2. AI Model &amp; Identification Run
            </div>
            <div style={{ display: 'flex', gap: '6px' }}>
              <button type="button" onClick={requestInit} style={tinyBtnStyle} title="Refresh available IDE models and graph skeleton">
                ↻ Refresh
              </button>
              <button type="button" onClick={onOpenSettings} style={tinyBtnStyle} title="Configure OpenAI / Ollama / Corporate AI endpoint">
                ⚙ AI Settings
              </button>
            </div>
          </div>

          {isLoadingInit && modelOptions.length === 0 ? (
            <div style={{ marginBottom: '10px' }}>
              <label style={fieldLabelStyle}>AI Model (IDE Built-in or Configured Endpoint):</label>
              <div
                style={{
                  ...selectInputStyle,
                  opacity: 0.78,
                  display: 'flex',
                  alignItems: 'center',
                  gap: '8px',
                }}
              >
                <span>⟳ Discovering available IDE &amp; CLI AI models...</span>
              </div>
            </div>
          ) : modelFamilies.length > 0 && activeSelection ? (
            <div
              style={{
                display: 'grid',
                gridTemplateColumns: 'minmax(190px, 1.85fr) minmax(135px, 1fr)',
                gap: '10px',
                marginBottom: '10px',
              }}
            >
              <div>
                <label style={fieldLabelStyle}>AI Model:</label>
                <select
                  value={activeSelection.family.familyKey}
                  onChange={(e) => handleFamilyChange(e.target.value)}
                  disabled={isRunning}
                  style={selectInputStyle}
                >
                  {modelFamilies.map((fam) => (
                    <option key={fam.familyKey} value={fam.familyKey}>
                      {fam.displayLabel}
                    </option>
                  ))}
                </select>
              </div>
              <div>
                <label style={fieldLabelStyle}>Thinking Level:</label>
                <select
                  value={activeSelection.variant.key}
                  onChange={(e) => handleEffortChange(e.target.value)}
                  disabled={isRunning || !activeSelection.family.hasMultipleEfforts}
                  style={{
                    ...selectInputStyle,
                    opacity: activeSelection.family.hasMultipleEfforts ? 1 : 0.65,
                  }}
                >
                  {activeSelection.family.variants.map((v) => (
                    <option key={v.key} value={v.key}>
                      {v.effortLabel}
                    </option>
                  ))}
                </select>
              </div>
            </div>
          ) : (
            <div
              style={{
                padding: '10px 12px',
                borderRadius: '5px',
                marginBottom: '10px',
                backgroundColor: 'rgba(210, 153, 34, 0.14)',
                border: '1px solid rgba(210, 153, 34, 0.4)',
                fontSize: '0.82rem',
              }}
            >
              <div style={{ fontWeight: 600, marginBottom: '4px', color: '#cca700' }}>
                No built-in IDE or local CLI AI models detected
              </div>
              <div style={{ opacity: 0.9, marginBottom: '8px' }}>
                Sign in to Antigravity (<code>agy</code>), GitHub Copilot (<code>vscode.lm</code>), Claude Code, or Codex CLI — or configure an OpenAI-compatible / Ollama endpoint in AI Settings.
              </div>
              <div style={{ display: 'flex', gap: '8px', flexWrap: 'wrap' }}>
                <button type="button" onClick={onOpenSettings} style={secondaryBtnStyle}>
                  ⚙ Configure AI Endpoint
                </button>
                <button type="button" onClick={() => copyText(fullPromptText)} style={secondaryBtnStyle}>
                  📋 Copy Prompt for Agent Chat
                </button>
              </div>
            </div>
          )}

          <div style={{ marginBottom: '12px' }}>
            <label style={fieldLabelStyle}>Optional Architect Instructions / Steering Hint:</label>
            <input
              type="text"
              value={customHint}
              onChange={(e) => setCustomHint(e.target.value)}
              disabled={isRunning}
              placeholder='e.g. "Group into 4–6 business domains, keep Infrastructure separate, descriptions in Russian"'
              style={textInputStyle}
            />
          </div>

          <div style={{ display: 'flex', alignItems: 'center', gap: '10px' }}>
            {!isRunning ? (
              <button
                type="button"
                onClick={handleRunAi}
                disabled={isLoadingInit || modelOptions.length === 0}
                style={{
                  ...primaryBtnStyle,
                  opacity: isLoadingInit || modelOptions.length === 0 ? 0.5 : 1,
                  cursor: isLoadingInit || modelOptions.length === 0 ? 'not-allowed' : 'pointer',
                }}
              >
                ✨ {workingDomains.length > 0 ? 'Re-Identify Domains with AI' : 'Identify Domains with AI'}
              </button>
            ) : (
              <>
                <button
                  type="button"
                  onClick={handleCancelAi}
                  style={{
                    ...secondaryBtnStyle,
                    borderColor: '#f14c4c',
                    color: '#f48771',
                  }}
                >
                  ■ Cancel ({(elapsedMs / 1000).toFixed(1)}s)
                </button>
                <button
                  type="button"
                  onClick={() => vscode?.postMessage({ type: 'DOMAIN_ID_SHOW_TERMINAL' })}
                  style={secondaryBtnStyle}
                  title="Focus the built-in VS Code Terminal tab streaming this AI run"
                >
                  &gt;_ Show Terminal
                </button>
              </>
            )}

            {runStage !== 'idle' && (
              <span style={{ fontSize: '0.82rem', opacity: 0.9 }}>{runMessage}</span>
            )}
          </div>

          {/* Transparent 3-step execution pipeline status */}
          {runStage !== 'idle' && (
            <div
              style={{
                marginTop: '12px',
                padding: '9px 11px',
                borderRadius: '5px',
                backgroundColor: 'var(--vscode-editor-background, #1a1a1a)',
                border: '1px solid var(--vscode-panel-border, #333)',
                fontSize: '0.8rem',
                display: 'flex',
                flexDirection: 'column',
                gap: '4px',
              }}
            >
              <div>
                ✓ <b>Step 1:</b> Attached CodeExplorer MCP server (6 read-only graph tools, {payloadKb} KB mission prompt)
              </div>
              <div style={{ color: runStage === 'error' ? '#f48771' : undefined }}>
                {runStage === 'calling_llm' || runStage === 'prompt_built'
                  ? `⟳ `
                  : runStage === 'error'
                    ? '✕ '
                    : runStage === 'cancelled'
                      ? '⊘ '
                      : '✓ '}
                <b>Step 2:</b> Agent exploring graph via MCP{' '}
                {isRunning ? `(${(elapsedMs / 1000).toFixed(1)}s elapsed — live in Terminal)` : elapsedMs > 0 ? `(${(elapsedMs / 1000).toFixed(1)}s)` : ''}
              </div>
              <div>
                {runStage === 'done'
                  ? `✓ `
                  : runStage === 'validating'
                    ? '⟳ '
                    : '○ '}
                <b>Step 3:</b> Validate JSON &amp; match canonical workspace modules
              </div>

              {runError && (
                <div style={{ marginTop: '6px', color: '#f48771', fontWeight: 500 }}>
                  Error: {runError}
                </div>
              )}

              {rawModelOutput && (
                <div style={{ marginTop: '4px' }}>
                  <button
                    type="button"
                    onClick={() => setShowRawOutput((v) => !v)}
                    style={linkBtnStyle}
                  >
                    {showRawOutput ? '▾ Hide Raw Model Response' : '▸ View Raw Model Response'}
                  </button>
                  {showRawOutput && (
                    <pre
                      style={{
                        marginTop: '6px',
                        maxHeight: '160px',
                        overflow: 'auto',
                        padding: '8px',
                        fontSize: '0.74rem',
                        backgroundColor: '#141414',
                        borderRadius: '4px',
                      }}
                    >
                      {rawModelOutput}
                    </pre>
                  )}
                </div>
              )}
            </div>
          )}
        </section>
      </div>

      {/* SECTION 3: Interactive Domain Cards Editor & Save Bar */}
      <section style={cardStyle}>
        <div
          style={{
            display: 'flex',
            flexWrap: 'wrap',
            justifyContent: 'space-between',
            alignItems: 'center',
            gap: '10px',
            marginBottom: '14px',
          }}
        >
          <div>
            <div style={{ display: 'flex', alignItems: 'center', gap: '8px' }}>
              <span style={{ fontWeight: 600, fontSize: '1rem', color: 'var(--vscode-foreground, #fff)' }}>
                3. Workspace Domains ({workingDomains.length})
              </span>
              {isDirty && (
                <span
                  style={{
                    fontSize: '0.74rem',
                    padding: '2px 8px',
                    borderRadius: '99px',
                    backgroundColor: 'rgba(0, 120, 212, 0.24)',
                    border: '1px solid #0078d4',
                    color: '#9cdcfe',
                    fontWeight: 600,
                  }}
                >
                  {isAiDraft ? '✨ Unsaved AI Draft — Review & Save' : '● Unsaved Edits'}
                </span>
              )}
              {saveToast && (
                <span style={{ fontSize: '0.8rem', color: '#73c991', fontWeight: 600 }}>
                  ✓ {saveToast}
                </span>
              )}
            </div>
            <div style={{ fontSize: '0.8rem', opacity: 0.78, marginTop: '2px' }}>
              Rename domains, edit descriptions, or reassign modules below before saving to <code>.ce/domains.json</code>.
            </div>
          </div>

          <div style={{ display: 'flex', alignItems: 'center', gap: '8px', flexWrap: 'wrap' }}>
            <button type="button" onClick={handleAddDomain} style={secondaryBtnStyle}>
              + Add Domain
            </button>
            {isDirty && (
              <button type="button" onClick={handleRevert} style={secondaryBtnStyle}>
                ↺ Revert
              </button>
            )}
            <button
              type="button"
              onClick={handleSaveDomains}
              disabled={isSaving || (workingDomains.length === 0 && savedConfig.domains.length === 0)}
              style={{
                ...primaryBtnStyle,
                backgroundColor: isDirty ? '#2ea043' : 'var(--vscode-button-background, #0e639c)',
              }}
            >
              💾 {isSaving ? 'Saving...' : 'Save to .ce/domains.json'}
            </button>
          </div>
        </div>

        {isLoadingInit && workingDomains.length === 0 ? (
          <div
            style={{
              padding: '24px 20px',
              textAlign: 'center',
              borderRadius: '6px',
              border: '1px dashed var(--vscode-panel-border, #444)',
              opacity: 0.78,
              fontSize: '0.88rem',
            }}
          >
            ⟳ Loading workspace domain configuration...
          </div>
        ) : workingDomains.length === 0 ? (
          <div
            style={{
              padding: '28px 20px',
              textAlign: 'center',
              borderRadius: '6px',
              border: '1px dashed var(--vscode-panel-border, #444)',
              opacity: 0.85,
            }}
          >
            <div style={{ fontSize: '1.02rem', fontWeight: 600, marginBottom: '6px' }}>
              No domains configured yet
            </div>
            <div style={{ fontSize: '0.85rem', opacity: 0.8 }}>
              Select an AI model in Step 2 and click <b>Identify Domains with AI</b> to generate a business domain map, or click <b>+ Add Domain</b> to group modules manually.
            </div>
          </div>
        ) : (
          <div
            style={{
              display: 'grid',
              gridTemplateColumns: 'repeat(auto-fill, minmax(330px, 1fr))',
              gap: '12px',
            }}
          >
            {workingDomains.map((dom, idx) => {
              const accent = dom.color || DOMAIN_COLORS[idx % DOMAIN_COLORS.length];
              const units =
                isMonolith && (dom.paths?.length || 0) > 0
                  ? (dom.paths || []).map((p) => ({ label: p, isPath: true }))
                  : [
                      ...(dom.projects || []).map((p) => ({ label: p, isPath: false })),
                      ...(dom.paths || []).map((p) => ({ label: p, isPath: true })),
                    ];

              return (
                <div
                  key={dom.id || idx}
                  style={{
                    display: 'flex',
                    flexDirection: 'column',
                    gap: '8px',
                    padding: '12px 14px',
                    borderRadius: '6px',
                    backgroundColor: 'var(--vscode-editor-background, #1b1c1f)',
                    border: '1px solid var(--vscode-panel-border, #333)',
                    borderLeft: `4px solid ${accent}`,
                  }}
                >
                  <div style={{ display: 'flex', alignItems: 'center', gap: '6px' }}>
                    <select
                      value={dom.codicon || 'symbol-namespace'}
                      onChange={(e) => updateDomainField(idx, { codicon: e.target.value, icon: undefined })}
                      title="Domain icon"
                      style={{
                        width: '44px',
                        padding: '4px',
                        backgroundColor: 'var(--vscode-dropdown-background, #2d2d2d)',
                        color: 'var(--vscode-dropdown-foreground, #fff)',
                        border: '1px solid var(--vscode-dropdown-border, #444)',
                        borderRadius: '4px',
                        fontSize: '0.9rem',
                      }}
                    >
                      {CODICON_OPTIONS.map((c) => (
                        <option key={c.id} value={c.id}>
                          {c.glyph} {c.label}
                        </option>
                      ))}
                    </select>

                    <input
                      type="text"
                      value={dom.displayName}
                      onChange={(e) => updateDomainField(idx, { displayName: e.target.value })}
                      placeholder="Domain Name"
                      style={{
                        ...textInputStyle,
                        fontWeight: 600,
                        fontSize: '0.92rem',
                        flex: '1 1 auto',
                      }}
                    />

                    <button
                      type="button"
                      onClick={() => removeDomain(idx)}
                      title="Remove domain (its modules move to Unassigned)"
                      style={{
                        ...tinyBtnStyle,
                        color: '#f48771',
                      }}
                    >
                      ✕
                    </button>
                  </div>

                  <input
                    type="text"
                    value={dom.description || ''}
                    onChange={(e) => updateDomainField(idx, { description: e.target.value })}
                    placeholder="Short description of domain responsibility..."
                    style={{
                      ...textInputStyle,
                      fontSize: '0.8rem',
                      opacity: 0.9,
                    }}
                  />

                  <div style={{ display: 'flex', flexWrap: 'wrap', gap: '5px', minHeight: '26px' }}>
                    {units.length === 0 && (
                      <span style={{ fontSize: '0.77rem', opacity: 0.6, fontStyle: 'italic' }}>
                        No modules assigned yet
                      </span>
                    )}
                    {units.map((u) => {
                      const meta = !u.isPath ? projectMetaMap.get(u.label.toLowerCase()) : undefined;
                      const tipParts = [u.label];
                      if (meta?.language) tipParts.push(`Language: ${meta.language}`);
                      if (meta?.endpoints?.length) tipParts.push(`Endpoints: ${meta.endpoints.join(', ')}`);
                      if (meta?.databases?.length) tipParts.push(`Databases: ${meta.databases.join(', ')}`);

                      return (
                        <span
                          key={`${u.isPath ? 'p' : 'm'}:${u.label}`}
                          title={tipParts.join('\n')}
                          style={{
                            display: 'inline-flex',
                            alignItems: 'center',
                            gap: '5px',
                            padding: '2px 7px',
                            borderRadius: '4px',
                            fontSize: '0.77rem',
                            backgroundColor: 'rgba(255,255,255,0.07)',
                            border: '1px solid rgba(255,255,255,0.12)',
                          }}
                        >
                          <span>
                            {codiconGlyph(dom.codicon, dom.icon)} {u.label}
                          </span>
                          {meta?.language && (
                            <span style={{ opacity: 0.6, fontSize: '0.7rem' }}>{meta.language}</span>
                          )}
                          <button
                            type="button"
                            onClick={() => removeUnitFromDomain(idx, u.label, u.isPath)}
                            title="Unassign from this domain"
                            style={{
                              border: 0,
                              background: 'none',
                              color: 'inherit',
                              opacity: 0.7,
                              cursor: 'pointer',
                              padding: '0 2px',
                              fontSize: '0.78rem',
                            }}
                          >
                            ×
                          </button>
                        </span>
                      );
                    })}
                  </div>

                  {unassignedUnits.length > 0 && (
                    <div style={{ marginTop: 'auto', paddingTop: '4px' }}>
                      <select
                        value=""
                        onChange={(e) => {
                          if (!e.target.value) return;
                          assignUnitToDomain(
                            idx,
                            e.target.value,
                            isMonolith && (skeleton?.sourceFolders.length || 0) > 0
                          );
                        }}
                        style={{
                          ...selectInputStyle,
                          padding: '4px 8px',
                          fontSize: '0.77rem',
                          opacity: 0.85,
                        }}
                      >
                        <option value="">+ Add unassigned module ({unassignedUnits.length} available)...</option>
                        {unassignedUnits.map((u) => (
                          <option key={u} value={u}>
                            {u}
                          </option>
                        ))}
                      </select>
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}

        {/* Unassigned Pool Footer */}
        {workingDomains.length > 0 && unassignedUnits.length > 0 && (
          <div
            style={{
              marginTop: '16px',
              padding: '12px 14px',
              borderRadius: '6px',
              backgroundColor: 'rgba(210, 153, 34, 0.1)',
              border: '1px solid rgba(210, 153, 34, 0.35)',
            }}
          >
            <div style={{ fontSize: '0.84rem', fontWeight: 600, color: '#cca700', marginBottom: '8px' }}>
              Unassigned Workspace Modules ({unassignedUnits.length})
            </div>
            <div style={{ display: 'flex', flexWrap: 'wrap', gap: '6px' }}>
              {unassignedUnits.map((u) => (
                <div
                  key={u}
                  style={{
                    display: 'inline-flex',
                    alignItems: 'center',
                    gap: '6px',
                    padding: '3px 8px',
                    borderRadius: '4px',
                    backgroundColor: 'var(--vscode-editor-background, #1e1e1e)',
                    border: '1px solid var(--vscode-panel-border, #3c3c3c)',
                    fontSize: '0.78rem',
                  }}
                >
                  <span>{u}</span>
                  <select
                    value=""
                    onChange={(e) => {
                      const targetIdx = Number(e.target.value);
                      if (!Number.isNaN(targetIdx)) {
                        assignUnitToDomain(
                          targetIdx,
                          u,
                          isMonolith && (skeleton?.sourceFolders.length || 0) > 0
                        );
                      }
                    }}
                    style={{
                      backgroundColor: 'var(--vscode-dropdown-background, #2d2d2d)',
                      color: 'var(--vscode-dropdown-foreground, #ccc)',
                      border: '1px solid var(--vscode-dropdown-border, #454545)',
                      borderRadius: '3px',
                      fontSize: '0.73rem',
                      padding: '1px 4px',
                    }}
                  >
                    <option value="">Assign to...</option>
                    {workingDomains.map((d, dIdx) => (
                      <option key={d.id || dIdx} value={dIdx}>
                        {d.displayName}
                      </option>
                    ))}
                  </select>
                </div>
              ))}
            </div>
          </div>
        )}
      </section>
    </div>
  );
};

const cardStyle: React.CSSProperties = {
  backgroundColor: 'var(--vscode-sideBar-background, #252526)',
  border: '1px solid var(--vscode-panel-border, #333)',
  borderRadius: '7px',
  padding: '16px 18px',
};

const statBoxStyle: React.CSSProperties = {
  padding: '8px 10px',
  borderRadius: '5px',
  backgroundColor: 'var(--vscode-editor-background, #1e1e1e)',
  border: '1px solid var(--vscode-panel-border, #333)',
  textAlign: 'center',
};

const miniChipStyle: React.CSSProperties = {
  fontSize: '0.73rem',
  padding: '1px 6px',
  borderRadius: '3px',
  backgroundColor: 'rgba(255,255,255,0.06)',
  border: '1px solid rgba(255,255,255,0.1)',
};

const fieldLabelStyle: React.CSSProperties = {
  display: 'block',
  fontSize: '0.79rem',
  fontWeight: 600,
  marginBottom: '5px',
};

const textInputStyle: React.CSSProperties = {
  width: '100%',
  padding: '6px 9px',
  backgroundColor: 'var(--vscode-input-background, #3c3c3c)',
  color: 'var(--vscode-input-foreground, #fff)',
  border: '1px solid var(--vscode-input-border, #555)',
  borderRadius: '4px',
  fontSize: '0.84rem',
  boxSizing: 'border-box',
};

const selectInputStyle: React.CSSProperties = {
  width: '100%',
  padding: '6px 9px',
  backgroundColor: 'var(--vscode-dropdown-background, #3c3c3c)',
  color: 'var(--vscode-dropdown-foreground, #fff)',
  border: '1px solid var(--vscode-dropdown-border, #555)',
  borderRadius: '4px',
  fontSize: '0.84rem',
  boxSizing: 'border-box',
};

const primaryBtnStyle: React.CSSProperties = {
  padding: '7px 14px',
  borderRadius: '4px',
  border: 0,
  backgroundColor: 'var(--vscode-button-background, #0e639c)',
  color: 'var(--vscode-button-foreground, #ffffff)',
  fontWeight: 600,
  fontSize: '0.84rem',
  cursor: 'pointer',
};

const secondaryBtnStyle: React.CSSProperties = {
  padding: '6px 11px',
  borderRadius: '4px',
  border: '1px solid var(--vscode-panel-border, #454545)',
  backgroundColor: 'var(--vscode-button-secondaryBackground, #313131)',
  color: 'var(--vscode-button-secondaryForeground, #cccccc)',
  fontWeight: 500,
  fontSize: '0.82rem',
  cursor: 'pointer',
};

const tinyBtnStyle: React.CSSProperties = {
  padding: '3px 8px',
  borderRadius: '4px',
  border: '1px solid var(--vscode-panel-border, #454545)',
  backgroundColor: 'transparent',
  color: 'var(--vscode-foreground, #cccccc)',
  fontSize: '0.75rem',
  cursor: 'pointer',
};

const linkBtnStyle: React.CSSProperties = {
  padding: 0,
  border: 0,
  background: 'none',
  color: 'var(--vscode-textLink-foreground, #3794ff)',
  fontSize: '0.78rem',
  cursor: 'pointer',
};
