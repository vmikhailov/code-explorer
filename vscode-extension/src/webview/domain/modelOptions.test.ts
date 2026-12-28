import * as assert from 'assert';
import {
  buildOverrideSettingsForOption,
  buildUnifiedModelOptions,
  groupUnifiedModelOptions,
  resolveActiveModelFamilySelection,
  resolvePreferredModelKey,
} from './modelOptions';
import type { ModelDescriptor } from '../components/SettingsView';

const builtinModels: ModelDescriptor[] = [
  {
    id: 'agy:gemini-4-carbon-medium',
    name: 'Gemini Carbon (Medium)',
    vendor: 'Antigravity',
    family: 'gemini-4-carbon-medium',
    provider: 'builtin',
  },
  {
    id: 'agy:gemini-4-carbon-high',
    name: 'Gemini Carbon (High)',
    vendor: 'Antigravity',
    family: 'gemini-4-carbon-high',
    provider: 'builtin',
  },
  {
    id: 'claude:sonnet@medium',
    name: 'Claude Sonnet (Medium)',
    vendor: 'Claude CLI',
    family: 'sonnet',
    provider: 'builtin',
  },
];

const externalModels: ModelDescriptor[] = [
  {
    id: 'qwen2.5-coder:7b',
    name: 'qwen2.5-coder:7b',
    vendor: 'OpenAI-Compatible',
    family: 'custom',
    provider: 'openai',
    description: 'External endpoint (http://localhost:11434/v1)',
  },
];

// 1. Unified options deduplicate configured openai model and keep builtin models
{
  const options = buildUnifiedModelOptions({
    builtinModels,
    externalModels,
    aiSettings: {
      provider: 'openai',
      model: 'qwen2.5-coder:7b',
      endpoint: 'http://localhost:11434/v1',
      apiKey: '',
    },
  });
  assert.strictEqual(options.length, 4);
  assert.strictEqual(
    options.filter((o) => o.key === 'openai:qwen2.5-coder:7b').length,
    1,
    'configured openai model must not duplicate externalModels entry'
  );

  // Preferred key follows saved openai provider + model
  const key = resolvePreferredModelKey(options, {
    provider: 'openai',
    model: 'qwen2.5-coder:7b',
  });
  assert.strictEqual(key, 'openai:qwen2.5-coder:7b');
}

// 2. Builtin saved preference resolves exact variant and groups efforts
{
  const options = buildUnifiedModelOptions({
    builtinModels,
    externalModels: [],
    aiSettings: {
      provider: 'builtin',
      model: 'agy:gemini-4-carbon-high',
    },
  });
  const key = resolvePreferredModelKey(options, {
    provider: 'builtin',
    model: 'agy:gemini-4-carbon-high',
  });
  assert.strictEqual(key, 'builtin:agy:gemini-4-carbon-high');

  const families = groupUnifiedModelOptions(options);
  const active = resolveActiveModelFamilySelection(families, key);
  assert.ok(active);
  assert.strictEqual(active.family.hasMultipleEfforts, true);
  assert.strictEqual(active.variant.effort, 'high');
}

// 3. Override settings never carry plaintext API keys
{
  const options = buildUnifiedModelOptions({
    builtinModels: [],
    externalModels,
    aiSettings: {
      provider: 'openai',
      model: 'qwen2.5-coder:7b',
      endpoint: 'http://localhost:11434/v1',
    },
  });
  const override = buildOverrideSettingsForOption(options[0]);
  assert.deepStrictEqual(override, {
    provider: 'openai',
    model: 'qwen2.5-coder:7b',
    endpoint: 'http://localhost:11434/v1',
  });
  assert.strictEqual('apiKey' in override, false);
}

console.log('modelOptions.test.ts: all assertions passed');
