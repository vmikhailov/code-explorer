import React, { useState, useEffect, useMemo } from 'react';
import {
  groupModelsByReasoningEffort,
  resolveBestEffortVariant,
} from '../domain/modelEffortGrouping';
import { OPENAI_ENDPOINT_PRESETS } from '../domain/modelOptions';
import {
  SettingsIcon,
  SparklesIcon,
  GlobeIcon,
  ShieldIcon,
  CpuIcon,
  PlugIcon,
  SaveIcon,
  XIcon,
  RefreshCwIcon,
  CheckCircleIcon,
  XCircleIcon,
  RotateCcwIcon,
} from './Icons';

export type AiProvider = 'builtin' | 'openai';

export type SettingsTabKey = 'ai' | 'packs' | 'engine';

export type RatchetRolloutPolicy = 'ratchet_existing' | 'strict' | 'warning_only';

export interface ProviderBackendStatus {
  id: 'vscode_lm' | 'agy' | 'claude' | 'codex' | 'openai';
  name: string;
  available: boolean;
  modelCount: number;
  detail: string;
}

export interface ModelDescriptor {
  id: string;
  name: string;
  vendor: string;
  family: string;
  provider: AiProvider;
  description?: string;
}

export interface AiSettings {
  provider: AiProvider;
  model: string;
  endpoint: string;
  apiKey: string;
  hasApiKey?: boolean;
  clearApiKey?: boolean;
}

export interface ExtensionGeneralSettings {
  packsRegistryUrl: string;
  packsOfflineMode: boolean;
  packsDefaultRatchetPolicy: RatchetRolloutPolicy;
  graphMaxNodes: number;
  graphMaxEdges: number;
  executablePath: string;
  mcpPromptToRegister: boolean;
}

export interface SettingsViewProps {
  initialTab?: SettingsTabKey;
  initialSettings?: Partial<AiSettings>;
  initialExtensionSettings?: Partial<ExtensionGeneralSettings>;
  availableBuiltinModels?: ModelDescriptor[];
  availableExternalModels?: ModelDescriptor[];
  backends?: ProviderBackendStatus[];
  onSaveSettings: (settings: AiSettings) => void;
  onSaveExtensionSettings?: (settings: ExtensionGeneralSettings) => void;
  onTestConnection: (settings: AiSettings) => void;
  onFetchOpenAiModels?: (endpoint: string, apiKey: string) => void;
  onRefreshBackends?: () => void;
  onClose: () => void;
  testResult?: { success: boolean; message: string } | null;
  isTesting?: boolean;
  isFetchingModels?: boolean;
  fetchModelsError?: string | null;
}

const DEFAULT_PACKS_REGISTRY_URL = 'https://code-explorer.app/packs';

const inputStyle: React.CSSProperties = {
  width: '100%',
  maxWidth: '520px',
  padding: '8px 10px',
  backgroundColor: 'var(--vscode-input-background, #3c3c3c)',
  color: 'var(--vscode-input-foreground, #fff)',
  border: '1px solid var(--vscode-input-border, #555)',
  borderRadius: '4px',
  fontSize: '0.88rem',
};

const secondaryBtnStyle: React.CSSProperties = {
  padding: '6px 12px',
  backgroundColor: 'var(--vscode-button-secondaryBackground, #3a3d41)',
  color: 'var(--vscode-button-secondaryForeground, #ffffff)',
  border: '1px solid var(--vscode-panel-border, #444)',
  borderRadius: '4px',
  cursor: 'pointer',
  fontWeight: 500,
  fontSize: '0.82rem',
  display: 'inline-flex',
  alignItems: 'center',
  gap: 6,
};

export const SettingsView: React.FC<SettingsViewProps> = ({
  initialTab = 'ai',
  initialSettings,
  initialExtensionSettings,
  availableBuiltinModels = [],
  availableExternalModels = [],
  backends = [],
  onSaveSettings,
  onSaveExtensionSettings,
  onTestConnection,
  onFetchOpenAiModels,
  onRefreshBackends,
  onClose,
  testResult,
  isTesting = false,
  isFetchingModels = false,
  fetchModelsError = null,
}) => {
  const [activeTab, setActiveTab] = useState<SettingsTabKey>(initialTab);

  // AI & Model connection state
  const [provider, setProvider] = useState<AiProvider>(
    initialSettings?.provider === 'openai' ? 'openai' : 'builtin'
  );
  const [model, setModel] = useState<string>(initialSettings?.model || '');
  const [endpoint, setEndpoint] = useState<string>(
    initialSettings?.endpoint || 'http://localhost:11434/v1'
  );
  const [apiKeyInput, setApiKeyInput] = useState<string>('');
  const [hasSavedApiKey, setHasSavedApiKey] = useState<boolean>(Boolean(initialSettings?.hasApiKey));
  const [clearApiKey, setClearApiKey] = useState<boolean>(false);

  // SIG & Packs + Graph & Engine settings state
  const [packsRegistryUrl, setPacksRegistryUrl] = useState<string>(
    initialExtensionSettings?.packsRegistryUrl || DEFAULT_PACKS_REGISTRY_URL
  );
  const [packsOfflineMode, setPacksOfflineMode] = useState<boolean>(
    Boolean(initialExtensionSettings?.packsOfflineMode)
  );
  const [packsDefaultRatchetPolicy, setPacksDefaultRatchetPolicy] = useState<RatchetRolloutPolicy>(
    initialExtensionSettings?.packsDefaultRatchetPolicy || 'ratchet_existing'
  );
  const [graphMaxNodes, setGraphMaxNodes] = useState<number>(
    initialExtensionSettings?.graphMaxNodes ?? 300
  );
  const [graphMaxEdges, setGraphMaxEdges] = useState<number>(
    initialExtensionSettings?.graphMaxEdges ?? 3000
  );
  const [executablePath, setExecutablePath] = useState<string>(
    initialExtensionSettings?.executablePath || ''
  );
  const [mcpPromptToRegister, setMcpPromptToRegister] = useState<boolean>(
    initialExtensionSettings?.mcpPromptToRegister ?? true
  );

  const [saveSuccess, setSaveSuccess] = useState<string | null>(null);

  useEffect(() => {
    if (initialSettings?.provider) {
      setProvider(initialSettings.provider === 'openai' ? 'openai' : 'builtin');
    }
    if (initialSettings?.model !== undefined) setModel(initialSettings.model);
    if (initialSettings?.endpoint !== undefined) setEndpoint(initialSettings.endpoint);
    if (initialSettings?.hasApiKey !== undefined) {
      setHasSavedApiKey(Boolean(initialSettings.hasApiKey));
      setApiKeyInput('');
      setClearApiKey(false);
    }
  }, [initialSettings]);

  useEffect(() => {
    if (!initialExtensionSettings) return;
    if (initialExtensionSettings.packsRegistryUrl !== undefined) {
      setPacksRegistryUrl(initialExtensionSettings.packsRegistryUrl || DEFAULT_PACKS_REGISTRY_URL);
    }
    if (initialExtensionSettings.packsOfflineMode !== undefined) {
      setPacksOfflineMode(Boolean(initialExtensionSettings.packsOfflineMode));
    }
    if (initialExtensionSettings.packsDefaultRatchetPolicy !== undefined) {
      setPacksDefaultRatchetPolicy(initialExtensionSettings.packsDefaultRatchetPolicy);
    }
    if (initialExtensionSettings.graphMaxNodes !== undefined) {
      setGraphMaxNodes(initialExtensionSettings.graphMaxNodes);
    }
    if (initialExtensionSettings.graphMaxEdges !== undefined) {
      setGraphMaxEdges(initialExtensionSettings.graphMaxEdges);
    }
    if (initialExtensionSettings.executablePath !== undefined) {
      setExecutablePath(initialExtensionSettings.executablePath);
    }
    if (initialExtensionSettings.mcpPromptToRegister !== undefined) {
      setMcpPromptToRegister(Boolean(initialExtensionSettings.mcpPromptToRegister));
    }
  }, [initialExtensionSettings]);

  const builtinFamilies = useMemo(
    () =>
      groupModelsByReasoningEffort(
        availableBuiltinModels.map((m) => ({
          key: m.id,
          modelId: m.id,
          rawName: m.name,
          vendor: m.vendor,
          provider: m.provider,
        }))
      ),
    [availableBuiltinModels]
  );

  const activeBuiltinSelection = useMemo(() => {
    if (!model) return null;
    for (const fam of builtinFamilies) {
      const hit = fam.variants.find((v) => v.key === model);
      if (hit) return { family: fam, variant: hit };
    }
    return null;
  }, [builtinFamilies, model]);

  const buildAiPayload = (): AiSettings => ({
    provider,
    model: model.trim(),
    endpoint: endpoint.trim(),
    apiKey: apiKeyInput.trim(),
    hasApiKey: hasSavedApiKey,
    clearApiKey,
  });

  const handleSaveAll = () => {
    const aiPayload = buildAiPayload();
    onSaveSettings(aiPayload);
    if (apiKeyInput.trim().length > 0) {
      setHasSavedApiKey(true);
      setApiKeyInput('');
      setClearApiKey(false);
    } else if (clearApiKey) {
      setHasSavedApiKey(false);
      setClearApiKey(false);
    }

    if (onSaveExtensionSettings) {
      onSaveExtensionSettings({
        packsRegistryUrl: packsRegistryUrl.trim() || DEFAULT_PACKS_REGISTRY_URL,
        packsOfflineMode,
        packsDefaultRatchetPolicy,
        graphMaxNodes: Math.max(0, Number.isFinite(graphMaxNodes) ? Math.floor(graphMaxNodes) : 300),
        graphMaxEdges: Math.max(0, Number.isFinite(graphMaxEdges) ? Math.floor(graphMaxEdges) : 3000),
        executablePath: executablePath.trim(),
        mcpPromptToRegister,
      });
    }

    setSaveSuccess('Settings saved and synced across open views.');
    setTimeout(() => setSaveSuccess(null), 3000);
  };

  const handleTest = () => {
    onTestConnection(buildAiPayload());
  };

  const handleFetchModels = () => {
    if (onFetchOpenAiModels) {
      onFetchOpenAiModels(endpoint.trim(), apiKeyInput.trim());
    }
  };

  const navItems: Array<{ key: SettingsTabKey; label: string; desc: string; icon: React.ReactNode }> = [
    {
      key: 'ai',
      label: 'AI & Models',
      desc: 'IDE/CLI agents & API endpoints',
      icon: <SparklesIcon size={15} />,
    },
    {
      key: 'packs',
      label: 'SIG & Packs',
      desc: 'Registry URL & ratchet defaults',
      icon: <ShieldIcon size={15} />,
    },
    {
      key: 'engine',
      label: 'Graph & Engine',
      desc: 'View limits, CLI binary & MCP',
      icon: <CpuIcon size={15} />,
    },
  ];

  return (
    <div
      style={{
        display: 'flex',
        flexDirection: 'column',
        height: '100%',
        width: '100%',
        backgroundColor: 'var(--vscode-editor-background, #1e1e1e)',
        color: 'var(--vscode-editor-foreground, #cccccc)',
        fontFamily: 'var(--font-family)',
        overflow: 'hidden',
      }}
    >
      {/* Top Header */}
      <div
        style={{
          display: 'flex',
          justifyContent: 'space-between',
          alignItems: 'center',
          padding: '16px 28px',
          borderBottom: '1px solid var(--vscode-panel-border, #333)',
          flexShrink: 0,
        }}
      >
        <div>
          <h2
            style={{
              fontSize: '1.25rem',
              fontWeight: 600,
              color: 'var(--vscode-foreground, #fff)',
              margin: 0,
              display: 'inline-flex',
              alignItems: 'center',
              gap: 8,
            }}
          >
            <SettingsIcon size={18} />
            <span>CodeExplorer Settings</span>
          </h2>
          <p style={{ margin: '3px 0 0', fontSize: '0.84rem', opacity: 0.78 }}>
            Shared AI connections (Domain Builder, SIG Wizard, Gate Editor), SIG pack registry, and engine limits.
          </p>
        </div>
        <button type="button" onClick={onClose} style={secondaryBtnStyle}>
          <XIcon size={13} />
          <span>Close</span>
        </button>
      </div>

      {/* Main Split Layout: Left Section Nav + Right Content */}
      <div style={{ display: 'flex', flex: 1, minHeight: 0, overflow: 'hidden' }}>
        <nav
          aria-label="Settings sections"
          style={{
            width: '220px',
            flexShrink: 0,
            borderRight: '1px solid var(--vscode-panel-border, #333)',
            padding: '16px 12px',
            display: 'flex',
            flexDirection: 'column',
            gap: '6px',
            backgroundColor: 'var(--vscode-sideBar-background, #252526)',
          }}
        >
          {navItems.map((item) => {
            const isActive = activeTab === item.key;
            return (
              <button
                key={item.key}
                type="button"
                onClick={() => setActiveTab(item.key)}
                style={{
                  textAlign: 'left',
                  padding: '10px 12px',
                  borderRadius: '6px',
                  border: isActive
                    ? '1px solid var(--vscode-focusBorder, #007fd4)'
                    : '1px solid transparent',
                  backgroundColor: isActive ? 'rgba(0, 127, 212, 0.14)' : 'transparent',
                  color: isActive
                    ? 'var(--vscode-foreground, #fff)'
                    : 'var(--vscode-editor-foreground, #ccc)',
                  cursor: 'pointer',
                  display: 'flex',
                  alignItems: 'flex-start',
                  gap: '10px',
                }}
              >
                <span style={{ marginTop: 2, opacity: isActive ? 1 : 0.75 }}>{item.icon}</span>
                <div>
                  <div style={{ fontSize: '0.88rem', fontWeight: 600 }}>{item.label}</div>
                  <div style={{ fontSize: '0.74rem', opacity: 0.72, marginTop: 2 }}>{item.desc}</div>
                </div>
              </button>
            );
          })}
        </nav>

        <div style={{ flex: 1, overflowY: 'auto', padding: '22px 28px' }}>
          {activeTab === 'ai' && (
            <div style={{ maxWidth: '820px' }}>
              {/* Detected Backends Status Strip */}
              <div
                style={{
                  backgroundColor: 'var(--vscode-sideBar-background, #252526)',
                  border: '1px solid var(--vscode-panel-border, #333)',
                  borderRadius: '6px',
                  padding: '14px 16px',
                  marginBottom: '20px',
                }}
              >
                <div
                  style={{
                    display: 'flex',
                    justifyContent: 'space-between',
                    alignItems: 'center',
                    marginBottom: '10px',
                  }}
                >
                  <strong style={{ fontSize: '0.86rem' }}>Detected AI Backends</strong>
                  {onRefreshBackends && (
                    <button type="button" onClick={onRefreshBackends} style={secondaryBtnStyle}>
                      <RefreshCwIcon size={12} />
                      <span>Re-scan</span>
                    </button>
                  )}
                </div>
                <div
                  style={{
                    display: 'grid',
                    gridTemplateColumns: 'repeat(auto-fit, minmax(210px, 1fr))',
                    gap: '8px',
                  }}
                >
                  {backends.map((b) => (
                    <div
                      key={b.id}
                      style={{
                        display: 'flex',
                        alignItems: 'center',
                        gap: '8px',
                        padding: '8px 10px',
                        borderRadius: '5px',
                        border: '1px solid var(--vscode-panel-border, #333)',
                        backgroundColor: b.available
                          ? 'rgba(16, 185, 129, 0.08)'
                          : 'rgba(128, 128, 128, 0.06)',
                      }}
                    >
                      <span style={{ color: b.available ? '#34d399' : '#9ca3af', display: 'inline-flex' }}>
                        {b.available ? <CheckCircleIcon size={14} /> : <XCircleIcon size={14} />}
                      </span>
                      <div style={{ minWidth: 0 }}>
                        <div style={{ fontSize: '0.8rem', fontWeight: 600 }}>{b.name}</div>
                        <div
                          style={{
                            fontSize: '0.72rem',
                            opacity: 0.78,
                            overflow: 'hidden',
                            textOverflow: 'ellipsis',
                            whiteSpace: 'nowrap',
                          }}
                          title={b.detail}
                        >
                          {b.detail}
                        </div>
                      </div>
                    </div>
                  ))}
                </div>
              </div>

              {/* Provider Selector Cards */}
              <div style={{ marginBottom: '20px' }}>
                <label style={{ display: 'block', fontSize: '0.88rem', fontWeight: 600, marginBottom: '10px' }}>
                  Active Inference Provider
                </label>
                <div
                  style={{
                    display: 'grid',
                    gridTemplateColumns: 'repeat(auto-fit, minmax(260px, 1fr))',
                    gap: '12px',
                  }}
                >
                  <div
                    onClick={() => setProvider('builtin')}
                    style={{
                      padding: '14px 16px',
                      borderRadius: '6px',
                      border: `2px solid ${
                        provider === 'builtin'
                          ? 'var(--vscode-focusBorder, #007fd4)'
                          : 'var(--vscode-panel-border, #333)'
                      }`,
                      backgroundColor:
                        provider === 'builtin'
                          ? 'rgba(0, 127, 212, 0.1)'
                          : 'var(--vscode-sideBar-background, #252526)',
                      cursor: 'pointer',
                    }}
                  >
                    <div style={{ display: 'flex', alignItems: 'center', gap: '8px', marginBottom: '6px' }}>
                      <span style={{ display: 'inline-flex', color: '#38bdf8' }}>
                        <SparklesIcon size={15} />
                      </span>
                      <strong style={{ fontSize: '0.92rem', color: '#38bdf8' }}>
                        IDE &amp; Local CLI Agents
                      </strong>
                      <span
                        style={{
                          fontSize: '0.68rem',
                          backgroundColor: '#059669',
                          color: '#fff',
                          padding: '2px 6px',
                          borderRadius: '3px',
                          fontWeight: 600,
                          marginLeft: 'auto',
                        }}
                      >
                        RECOMMENDED
                      </span>
                    </div>
                    <p style={{ margin: 0, fontSize: '0.8rem', opacity: 0.85, lineHeight: 1.4 }}>
                      Uses Antigravity (<code>agy</code>), VS Code Copilot (<code>vscode.lm</code>), Claude Code, or Codex CLI with your existing IDE sign-in.
                    </p>
                  </div>

                  <div
                    onClick={() => setProvider('openai')}
                    style={{
                      padding: '14px 16px',
                      borderRadius: '6px',
                      border: `2px solid ${
                        provider === 'openai'
                          ? 'var(--vscode-focusBorder, #007fd4)'
                          : 'var(--vscode-panel-border, #333)'
                      }`,
                      backgroundColor:
                        provider === 'openai'
                          ? 'rgba(0, 127, 212, 0.1)'
                          : 'var(--vscode-sideBar-background, #252526)',
                      cursor: 'pointer',
                    }}
                  >
                    <div style={{ display: 'flex', alignItems: 'center', gap: '8px', marginBottom: '6px' }}>
                      <span style={{ display: 'inline-flex', color: '#fbbf24' }}>
                        <GlobeIcon size={15} />
                      </span>
                      <strong style={{ fontSize: '0.92rem', color: '#fbbf24' }}>
                        OpenAI-Compatible API
                      </strong>
                    </div>
                    <p style={{ margin: 0, fontSize: '0.8rem', opacity: 0.85, lineHeight: 1.4 }}>
                      Connect to Ollama, LM Studio, vLLM, OpenAI, OpenRouter, or any corporate OpenAI-compatible gateway.
                    </p>
                  </div>
                </div>
              </div>

              {/* Provider Configuration Form */}
              <div
                style={{
                  backgroundColor: 'var(--vscode-sideBar-background, #252526)',
                  border: '1px solid var(--vscode-panel-border, #333)',
                  borderRadius: '6px',
                  padding: '18px 20px',
                }}
              >
                {provider === 'builtin' && (
                  <div>
                    <h3 style={{ fontSize: '0.96rem', fontWeight: 600, margin: '0 0 12px', color: '#38bdf8' }}>
                      Default IDE / CLI Model
                    </h3>
                    <div
                      style={{
                        display: 'grid',
                        gridTemplateColumns: 'minmax(220px, 320px) minmax(150px, 190px)',
                        gap: '12px',
                        marginBottom: '10px',
                        maxWidth: '530px',
                      }}
                    >
                      <div>
                        <label style={{ display: 'block', fontSize: '0.82rem', marginBottom: '6px' }}>
                          AI Model Family:
                        </label>
                        <select
                          value={activeBuiltinSelection ? activeBuiltinSelection.family.familyKey : ''}
                          onChange={(e) => {
                            const nextKey = e.target.value;
                            if (!nextKey) {
                              setModel('');
                              return;
                            }
                            const fam = builtinFamilies.find((f) => f.familyKey === nextKey);
                            if (fam) {
                              const chosen = resolveBestEffortVariant(
                                fam,
                                activeBuiltinSelection?.variant.effort
                              );
                              setModel(chosen.key);
                            }
                          }}
                          style={inputStyle}
                        >
                          <option value="">-- Automatic (Default Active IDE Model) --</option>
                          {builtinFamilies.map((fam) => (
                            <option key={fam.familyKey} value={fam.familyKey}>
                              {fam.displayLabel}
                            </option>
                          ))}
                        </select>
                      </div>
                      <div>
                        <label style={{ display: 'block', fontSize: '0.82rem', marginBottom: '6px' }}>
                          Thinking Level:
                        </label>
                        <select
                          value={activeBuiltinSelection ? activeBuiltinSelection.variant.key : ''}
                          onChange={(e) => setModel(e.target.value)}
                          disabled={!activeBuiltinSelection || !activeBuiltinSelection.family.hasMultipleEfforts}
                          style={{
                            ...inputStyle,
                            opacity:
                              activeBuiltinSelection && activeBuiltinSelection.family.hasMultipleEfforts
                                ? 1
                                : 0.65,
                          }}
                        >
                          {activeBuiltinSelection ? (
                            activeBuiltinSelection.family.variants.map((v) => (
                              <option key={v.key} value={v.key}>
                                {v.effortLabel}
                              </option>
                            ))
                          ) : (
                            <option value="">Auto</option>
                          )}
                        </select>
                      </div>
                    </div>
                    <p style={{ margin: 0, fontSize: '0.78rem', opacity: 0.75 }}>
                      {builtinFamilies.length > 0
                        ? `Discovered ${builtinFamilies.length} model families (${availableBuiltinModels.length} reasoning variants).`
                        : 'No IDE/CLI models detected yet. Sign in to Antigravity, Copilot, Claude Code, or Codex CLI — or switch to OpenAI-Compatible API.'}
                    </p>
                  </div>
                )}

                {provider === 'openai' && (
                  <div>
                    <h3 style={{ fontSize: '0.96rem', fontWeight: 600, margin: '0 0 12px', color: '#fbbf24' }}>
                      OpenAI-Compatible Endpoint Configuration
                    </h3>

                    {/* Quick Presets */}
                    <div style={{ display: 'flex', flexWrap: 'wrap', gap: '6px', marginBottom: '14px' }}>
                      {OPENAI_ENDPOINT_PRESETS.map((preset) => (
                        <button
                          key={preset.id}
                          type="button"
                          onClick={() => {
                            setEndpoint(preset.endpoint);
                            if (!model) setModel(preset.sampleModel);
                          }}
                          style={{
                            ...secondaryBtnStyle,
                            fontSize: '0.76rem',
                            padding: '4px 10px',
                            borderColor:
                              endpoint.replace(/\/$/, '') === preset.endpoint
                                ? 'var(--vscode-focusBorder, #007fd4)'
                                : 'var(--vscode-panel-border, #444)',
                          }}
                        >
                          {preset.label}
                        </button>
                      ))}
                    </div>

                    <div style={{ marginBottom: '14px' }}>
                      <label style={{ display: 'block', fontSize: '0.82rem', marginBottom: '5px' }}>
                        Endpoint Base URL:
                      </label>
                      <div style={{ display: 'flex', gap: '8px', alignItems: 'center', maxWidth: '640px' }}>
                        <input
                          type="text"
                          value={endpoint}
                          onChange={(e) => setEndpoint(e.target.value)}
                          placeholder="http://localhost:11434/v1"
                          style={inputStyle}
                        />
                        {onFetchOpenAiModels && (
                          <button
                            type="button"
                            onClick={handleFetchModels}
                            disabled={isFetchingModels || !endpoint.trim()}
                            style={{ ...secondaryBtnStyle, whiteSpace: 'nowrap' }}
                          >
                            <RefreshCwIcon size={12} />
                            <span>{isFetchingModels ? 'Fetching...' : 'Fetch Models'}</span>
                          </button>
                        )}
                      </div>
                      {fetchModelsError && (
                        <div style={{ marginTop: 4, fontSize: '0.78rem', color: '#f87171' }}>
                          {fetchModelsError}
                        </div>
                      )}
                    </div>

                    <div style={{ marginBottom: '14px' }}>
                      <label style={{ display: 'block', fontSize: '0.82rem', marginBottom: '5px' }}>
                        Model ID:
                      </label>
                      {availableExternalModels.length > 0 && (
                        <select
                          value={
                            availableExternalModels.some((m) => m.id === model) ? model : ''
                          }
                          onChange={(e) => {
                            if (e.target.value) setModel(e.target.value);
                          }}
                          style={{ ...inputStyle, marginBottom: '8px' }}
                        >
                          <option value="">
                            -- Pick from {availableExternalModels.length} fetched model(s) --
                          </option>
                          {availableExternalModels.map((m) => (
                            <option key={m.id} value={m.id}>
                              {m.id}
                            </option>
                          ))}
                        </select>
                      )}
                      <input
                        type="text"
                        value={model}
                        onChange={(e) => setModel(e.target.value)}
                        placeholder="qwen2.5-coder:7b"
                        style={inputStyle}
                      />
                    </div>

                    <div style={{ marginBottom: '6px' }}>
                      <div
                        style={{
                          display: 'flex',
                          alignItems: 'center',
                          gap: '10px',
                          marginBottom: '5px',
                        }}
                      >
                        <label style={{ fontSize: '0.82rem' }}>API Key (Stored in VS Code SecretStorage):</label>
                        {hasSavedApiKey && !clearApiKey && (
                          <span
                            style={{
                              fontSize: '0.72rem',
                              color: '#34d399',
                              backgroundColor: 'rgba(16, 185, 129, 0.14)',
                              padding: '1px 7px',
                              borderRadius: '3px',
                              fontWeight: 600,
                            }}
                          >
                            ✓ Saved securely
                          </span>
                        )}
                        {hasSavedApiKey && !clearApiKey && (
                          <button
                            type="button"
                            onClick={() => {
                              setClearApiKey(true);
                              setApiKeyInput('');
                            }}
                            style={{
                              ...secondaryBtnStyle,
                              fontSize: '0.72rem',
                              padding: '2px 8px',
                            }}
                          >
                            Clear Key
                          </button>
                        )}
                      </div>
                      <input
                        type="password"
                        value={apiKeyInput}
                        onChange={(e) => {
                          setApiKeyInput(e.target.value);
                          if (e.target.value.length > 0) setClearApiKey(false);
                        }}
                        placeholder={
                          hasSavedApiKey && !clearApiKey
                            ? '•••••••• (leave blank to keep saved secret)'
                            : 'sk-... (optional for local Ollama / LM Studio)'
                        }
                        style={inputStyle}
                      />
                    </div>
                  </div>
                )}

                {/* Test Connection */}
                <div
                  style={{
                    marginTop: '16px',
                    paddingTop: '14px',
                    borderTop: '1px solid var(--vscode-panel-border, #333)',
                    display: 'flex',
                    alignItems: 'center',
                    gap: '12px',
                    flexWrap: 'wrap',
                  }}
                >
                  <button
                    type="button"
                    onClick={handleTest}
                    disabled={isTesting}
                    style={{
                      ...secondaryBtnStyle,
                      cursor: isTesting ? 'wait' : 'pointer',
                    }}
                  >
                    <PlugIcon size={13} />
                    <span>{isTesting ? 'Testing connection...' : 'Test Connection'}</span>
                  </button>
                  {testResult && (
                    <span
                      style={{
                        fontSize: '0.83rem',
                        color: testResult.success ? '#34d399' : '#f87171',
                        fontWeight: 500,
                      }}
                    >
                      {testResult.success ? '✓ ' : '✗ '}
                      {testResult.message}
                    </span>
                  )}
                </div>
              </div>
            </div>
          )}

          {activeTab === 'packs' && (
            <div style={{ maxWidth: '720px' }}>
              <div
                style={{
                  backgroundColor: 'var(--vscode-sideBar-background, #252526)',
                  border: '1px solid var(--vscode-panel-border, #333)',
                  borderRadius: '6px',
                  padding: '18px 20px',
                }}
              >
                <h3 style={{ fontSize: '0.96rem', fontWeight: 600, margin: '0 0 14px', color: '#38bdf8' }}>
                  Semantic Invariant Gate (SIG) Pack Registry
                </h3>

                <div style={{ marginBottom: '16px' }}>
                  <label style={{ display: 'block', fontSize: '0.82rem', marginBottom: '6px' }}>
                    Pack Registry Base URL:
                  </label>
                  <div style={{ display: 'flex', gap: '8px', alignItems: 'center', maxWidth: '620px' }}>
                    <input
                      type="text"
                      value={packsRegistryUrl}
                      onChange={(e) => setPacksRegistryUrl(e.target.value)}
                      placeholder={DEFAULT_PACKS_REGISTRY_URL}
                      style={inputStyle}
                    />
                    <button
                      type="button"
                      onClick={() => setPacksRegistryUrl(DEFAULT_PACKS_REGISTRY_URL)}
                      style={secondaryBtnStyle}
                      title="Reset to official CodeExplorer registry"
                    >
                      <RotateCcwIcon size={12} />
                      <span>Reset</span>
                    </button>
                  </div>
                  <p style={{ margin: '5px 0 0', fontSize: '0.76rem', opacity: 0.75 }}>
                    Point to a corporate static mirror or internal GitHub raw URL for air-gapped teams.
                  </p>
                </div>

                <div style={{ marginBottom: '16px' }}>
                  <label style={{ display: 'block', fontSize: '0.82rem', marginBottom: '6px' }}>
                    Default Pack Rollout Policy:
                  </label>
                  <select
                    value={packsDefaultRatchetPolicy}
                    onChange={(e) =>
                      setPacksDefaultRatchetPolicy(e.target.value as RatchetRolloutPolicy)
                    }
                    style={inputStyle}
                  >
                    <option value="ratchet_existing">
                      Ratchet existing debt (Recommended — baseline current violations, block new ones)
                    </option>
                    <option value="strict">
                      Strict zero-tolerance (fail immediately on existing violations)
                    </option>
                    <option value="warning_only">
                      Soft onboarding (install all pack gates as Warning)
                    </option>
                  </select>
                </div>

                <label
                  style={{
                    display: 'flex',
                    alignItems: 'center',
                    gap: '8px',
                    fontSize: '0.84rem',
                    cursor: 'pointer',
                  }}
                >
                  <input
                    type="checkbox"
                    checked={packsOfflineMode}
                    onChange={(e) => setPacksOfflineMode(e.target.checked)}
                  />
                  <span>Offline mode (use local cache &amp; built-in core pack only)</span>
                </label>
              </div>
            </div>
          )}

          {activeTab === 'engine' && (
            <div style={{ maxWidth: '720px' }}>
              <div
                style={{
                  backgroundColor: 'var(--vscode-sideBar-background, #252526)',
                  border: '1px solid var(--vscode-panel-border, #333)',
                  borderRadius: '6px',
                  padding: '18px 20px',
                }}
              >
                <h3 style={{ fontSize: '0.96rem', fontWeight: 600, margin: '0 0 14px', color: '#38bdf8' }}>
                  Graph Rendering &amp; CLI Engine
                </h3>

                <div
                  style={{
                    display: 'grid',
                    gridTemplateColumns: 'repeat(auto-fit, minmax(220px, 1fr))',
                    gap: '14px',
                    marginBottom: '16px',
                    maxWidth: '520px',
                  }}
                >
                  <div>
                    <label style={{ display: 'block', fontSize: '0.82rem', marginBottom: '5px' }}>
                      Graph Auto-Load Max Nodes (0 = unlimited):
                    </label>
                    <input
                      type="number"
                      min={0}
                      value={graphMaxNodes}
                      onChange={(e) => setGraphMaxNodes(Number(e.target.value))}
                      style={inputStyle}
                    />
                  </div>
                  <div>
                    <label style={{ display: 'block', fontSize: '0.82rem', marginBottom: '5px' }}>
                      Graph Auto-Load Max Edges (0 = unlimited):
                    </label>
                    <input
                      type="number"
                      min={0}
                      value={graphMaxEdges}
                      onChange={(e) => setGraphMaxEdges(Number(e.target.value))}
                      style={inputStyle}
                    />
                  </div>
                </div>

                <div style={{ marginBottom: '16px' }}>
                  <label style={{ display: 'block', fontSize: '0.82rem', marginBottom: '5px' }}>
                    Custom <code>ce</code> Executable Path (blank = bundled binary):
                  </label>
                  <input
                    type="text"
                    value={executablePath}
                    onChange={(e) => setExecutablePath(e.target.value)}
                    placeholder="Leave empty to use bundled native binary"
                    style={inputStyle}
                  />
                </div>

                <label
                  style={{
                    display: 'flex',
                    alignItems: 'center',
                    gap: '8px',
                    fontSize: '0.84rem',
                    cursor: 'pointer',
                  }}
                >
                  <input
                    type="checkbox"
                    checked={mcpPromptToRegister}
                    onChange={(e) => setMcpPromptToRegister(e.target.checked)}
                  />
                  <span>Prompt to register CodeExplorer MCP server for AI coding agents</span>
                </label>
              </div>
            </div>
          )}
        </div>
      </div>

      {/* Persistent Footer Save Bar */}
      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          gap: '14px',
          padding: '14px 28px',
          borderTop: '1px solid var(--vscode-panel-border, #333)',
          backgroundColor: 'var(--vscode-sideBar-background, #252526)',
          flexShrink: 0,
        }}
      >
        <button
          type="button"
          onClick={handleSaveAll}
          style={{
            padding: '8px 20px',
            backgroundColor: 'var(--vscode-button-background, #0e639c)',
            color: 'var(--vscode-button-foreground, #ffffff)',
            border: 'none',
            borderRadius: '4px',
            cursor: 'pointer',
            fontWeight: 600,
            fontSize: '0.88rem',
            display: 'inline-flex',
            alignItems: 'center',
            gap: 6,
          }}
        >
          <SaveIcon size={14} />
          <span>Save Settings</span>
        </button>
        {saveSuccess && (
          <span style={{ color: '#34d399', fontSize: '0.85rem', fontWeight: 600 }}>
            ✓ {saveSuccess}
          </span>
        )}
      </div>
    </div>
  );
};
