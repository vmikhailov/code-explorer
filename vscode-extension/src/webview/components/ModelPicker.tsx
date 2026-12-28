import React, { useMemo } from 'react';
import type { AiSettings, ModelDescriptor } from './SettingsView';
import {
  buildUnifiedModelOptions,
  groupUnifiedModelOptions,
  pickVariantForFamily,
  resolveActiveModelFamilySelection,
  type UnifiedModelOption,
} from '../domain/modelOptions';
import { CopyIcon, RefreshCwIcon, SettingsIcon } from './Icons';

export interface ModelPickerProps {
  aiSettings?: Partial<AiSettings> | null;
  builtinModels: readonly ModelDescriptor[];
  externalModels: readonly ModelDescriptor[];
  selectedKey: string;
  onChangeKey: (nextKey: string) => void;
  disabled?: boolean;
  isLoading?: boolean;
  onOpenSettings: () => void;
  onRefresh?: () => void;
  onCopyPromptFallback?: () => void;
  title?: string;
  compact?: boolean;
}

const fieldLabelStyle: React.CSSProperties = {
  display: 'block',
  fontSize: '0.78rem',
  opacity: 0.85,
  marginBottom: '5px',
  fontWeight: 500,
};

const selectInputStyle: React.CSSProperties = {
  width: '100%',
  padding: '6px 9px',
  borderRadius: '4px',
  border: '1px solid var(--vscode-input-border, #555)',
  backgroundColor: 'var(--vscode-input-background, #3c3c3c)',
  color: 'var(--vscode-input-foreground, #fff)',
  fontSize: '0.84rem',
};

const tinyBtnStyle: React.CSSProperties = {
  padding: '4px 8px',
  borderRadius: '4px',
  border: '1px solid var(--vscode-panel-border, #444)',
  backgroundColor: 'var(--vscode-button-secondaryBackground, #3a3d41)',
  color: 'var(--vscode-button-secondaryForeground, #fff)',
  fontSize: '0.76rem',
  cursor: 'pointer',
  display: 'inline-flex',
  alignItems: 'center',
  gap: 4,
};

const secondaryBtnStyle: React.CSSProperties = {
  padding: '6px 12px',
  borderRadius: '4px',
  border: '1px solid var(--vscode-panel-border, #444)',
  backgroundColor: 'var(--vscode-button-secondaryBackground, #3a3d41)',
  color: 'var(--vscode-button-secondaryForeground, #fff)',
  fontSize: '0.82rem',
  cursor: 'pointer',
  display: 'inline-flex',
  alignItems: 'center',
  gap: 5,
};

/**
 * Shared AI Model & Thinking Level picker used across Domain Builder,
 * SIG Configuration Wizard, and Gate Editor.
 */
export const ModelPicker: React.FC<ModelPickerProps> = ({
  aiSettings,
  builtinModels,
  externalModels,
  selectedKey,
  onChangeKey,
  disabled = false,
  isLoading = false,
  onOpenSettings,
  onRefresh,
  onCopyPromptFallback,
  title,
  compact = false,
}) => {
  const options = useMemo<UnifiedModelOption[]>(
    () => buildUnifiedModelOptions({ builtinModels, externalModels, aiSettings }),
    [builtinModels, externalModels, aiSettings]
  );

  const families = useMemo(() => groupUnifiedModelOptions(options), [options]);

  const activeSelection = useMemo(
    () => resolveActiveModelFamilySelection(families, selectedKey),
    [families, selectedKey]
  );

  const handleFamilyChange = (nextFamilyKey: string) => {
    const nextKey = pickVariantForFamily(families, nextFamilyKey, activeSelection?.variant.effort);
    if (nextKey) {
      onChangeKey(nextKey);
    }
  };

  return (
    <div>
      {title && (
        <div
          style={{
            display: 'flex',
            justifyContent: 'space-between',
            alignItems: 'center',
            marginBottom: '10px',
          }}
        >
          <div style={{ fontWeight: 600, fontSize: '0.94rem', color: 'var(--vscode-foreground, #fff)' }}>
            {title}
          </div>
          <div style={{ display: 'flex', gap: '6px' }}>
            {onRefresh && (
              <button
                type="button"
                onClick={onRefresh}
                disabled={disabled}
                style={tinyBtnStyle}
                title="Refresh available IDE/CLI models and endpoints"
              >
                <RefreshCwIcon size={11} />
                <span>Refresh</span>
              </button>
            )}
            <button
              type="button"
              onClick={onOpenSettings}
              style={tinyBtnStyle}
              title="Open CodeExplorer AI & Model Settings"
            >
              <SettingsIcon size={11} />
              <span>Model Settings</span>
            </button>
          </div>
        </div>
      )}

      {isLoading && options.length === 0 ? (
        <div style={{ marginBottom: compact ? 0 : '10px' }}>
          {!compact && <label style={fieldLabelStyle}>AI Model:</label>}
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
      ) : families.length > 0 && activeSelection ? (
        <div
          style={{
            display: 'grid',
            gridTemplateColumns: compact
              ? 'minmax(170px, 1.8fr) minmax(120px, 1fr) auto'
              : 'minmax(190px, 1.85fr) minmax(135px, 1fr)',
            gap: '10px',
            alignItems: 'end',
            marginBottom: compact ? 0 : '10px',
          }}
        >
          <div>
            <label style={fieldLabelStyle}>AI Model:</label>
            <select
              value={activeSelection.family.familyKey}
              onChange={(e) => handleFamilyChange(e.target.value)}
              disabled={disabled}
              style={selectInputStyle}
            >
              {families.map((fam) => (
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
              onChange={(e) => onChangeKey(e.target.value)}
              disabled={disabled || !activeSelection.family.hasMultipleEfforts}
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
          {compact && (
            <button
              type="button"
              onClick={onOpenSettings}
              style={{ ...tinyBtnStyle, height: '30px' }}
              title="Configure AI Models & Endpoints"
            >
              <SettingsIcon size={12} />
            </button>
          )}
        </div>
      ) : (
        <div
          style={{
            padding: '10px 12px',
            borderRadius: '5px',
            marginBottom: compact ? 0 : '10px',
            backgroundColor: 'rgba(210, 153, 34, 0.14)',
            border: '1px solid rgba(210, 153, 34, 0.4)',
            fontSize: '0.82rem',
          }}
        >
          <div style={{ fontWeight: 600, marginBottom: '4px', color: '#cca700' }}>
            No AI model connected
          </div>
          <div style={{ opacity: 0.9, marginBottom: '8px' }}>
            Sign in to Antigravity (<code>agy</code>), GitHub Copilot (<code>vscode.lm</code>), Claude Code, or Codex CLI — or configure an OpenAI-compatible / Ollama endpoint in Settings.
          </div>
          <div style={{ display: 'flex', gap: '8px', flexWrap: 'wrap' }}>
            <button type="button" onClick={onOpenSettings} style={secondaryBtnStyle}>
              <SettingsIcon size={13} />
              <span>Configure AI Connection</span>
            </button>
            {onCopyPromptFallback && (
              <button type="button" onClick={onCopyPromptFallback} style={secondaryBtnStyle}>
                <CopyIcon size={13} />
                <span>Copy Prompt for Agent Chat</span>
              </button>
            )}
          </div>
        </div>
      )}
    </div>
  );
};
