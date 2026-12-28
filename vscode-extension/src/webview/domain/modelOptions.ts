import type { AiProvider, AiSettings, ModelDescriptor } from '../components/SettingsView';
import {
  groupModelsByReasoningEffort,
  resolveBestEffortVariant,
  type ModelFamilyGroup,
  type ReasoningEffortKey,
} from './modelEffortGrouping';

export interface UnifiedModelOption {
  key: string;
  label: string;
  rawName: string;
  group: 'builtin' | 'endpoint';
  provider: AiProvider;
  modelId: string;
  vendor: string;
  endpoint?: string;
}

export interface EndpointPreset {
  id: string;
  label: string;
  endpoint: string;
  sampleModel: string;
  requiresKey: boolean;
}

export const OPENAI_ENDPOINT_PRESETS: readonly EndpointPreset[] = [
  {
    id: 'ollama',
    label: 'Ollama (Local)',
    endpoint: 'http://localhost:11434/v1',
    sampleModel: 'qwen2.5-coder:7b',
    requiresKey: false,
  },
  {
    id: 'lmstudio',
    label: 'LM Studio (Local)',
    endpoint: 'http://localhost:1234/v1',
    sampleModel: 'local-model',
    requiresKey: false,
  },
  {
    id: 'openai',
    label: 'OpenAI',
    endpoint: 'https://api.openai.com/v1',
    sampleModel: 'gpt-4o-mini',
    requiresKey: true,
  },
  {
    id: 'openrouter',
    label: 'OpenRouter',
    endpoint: 'https://openrouter.ai/api/v1',
    sampleModel: 'anthropic/claude-sonnet-4',
    requiresKey: true,
  },
];

/**
 * Builds the deduplicated list of selectable models across built-in IDE/CLI
 * backends and any configured OpenAI-compatible endpoint.
 */
export function buildUnifiedModelOptions(params: {
  builtinModels: readonly ModelDescriptor[];
  externalModels: readonly ModelDescriptor[];
  aiSettings?: Partial<AiSettings> | null;
}): UnifiedModelOption[] {
  const { builtinModels, externalModels, aiSettings } = params;
  const opts: UnifiedModelOption[] = [];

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
      });
    }
  }

  return opts;
}

/**
 * Picks the best matching model option key given the user's saved `aiSettings`
 * and an optional current in-session selection.
 */
export function resolvePreferredModelKey(
  options: readonly UnifiedModelOption[],
  aiSettings?: Partial<AiSettings> | null,
  currentKey?: string
): string {
  if (options.length === 0) {
    return '';
  }
  if (currentKey && options.some((o) => o.key === currentKey)) {
    return currentKey;
  }
  if (aiSettings?.provider === 'openai') {
    if (aiSettings.model) {
      const exact = options.find((o) => o.provider === 'openai' && o.modelId === aiSettings.model);
      if (exact) return exact.key;
    }
    const anyOpenAi = options.find((o) => o.provider === 'openai');
    if (anyOpenAi) return anyOpenAi.key;
  }
  if (aiSettings?.model) {
    const exact = options.find((o) => o.modelId === aiSettings.model);
    if (exact) return exact.key;
  }
  return options[0].key;
}

/**
 * Resolves the active family + effort variant for a selected key.
 */
export function resolveActiveModelFamilySelection(
  families: readonly ModelFamilyGroup<UnifiedModelOption>[],
  selectedKey: string
) {
  for (const fam of families) {
    const hit = fam.variants.find((v) => v.key === selectedKey);
    if (hit) {
      return { family: fam, variant: hit };
    }
  }
  if (families.length > 0) {
    const firstFam = families[0];
    return { family: firstFam, variant: resolveBestEffortVariant(firstFam) };
  }
  return null;
}

export function pickVariantForFamily(
  families: readonly ModelFamilyGroup<UnifiedModelOption>[],
  nextFamilyKey: string,
  prevEffort?: ReasoningEffortKey
): string | null {
  const targetFam = families.find((f) => f.familyKey === nextFamilyKey);
  if (!targetFam) return null;
  return resolveBestEffortVariant(targetFam, prevEffort).key;
}

export function groupUnifiedModelOptions(
  options: readonly UnifiedModelOption[]
): ModelFamilyGroup<UnifiedModelOption>[] {
  return groupModelsByReasoningEffort(options);
}

/**
 * Builds the `overrideSettings` payload sent to `LlmBridgeService.sendPrompt`.
 * Intentionally omits raw API keys (resolved securely from SecretStorage on the host).
 */
export function buildOverrideSettingsForOption(option: UnifiedModelOption): Partial<AiSettings> {
  return {
    provider: option.provider,
    model: option.modelId,
    ...(option.endpoint ? { endpoint: option.endpoint } : {}),
  };
}
