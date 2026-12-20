import test from 'node:test';
import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import {
  buildDomainIdentificationPrompt,
  buildDomainsConfigFromEditedList,
  clearDomainsFile,
  collectDomainSkeleton,
  discoverSourceFolders,
  executeDomainIdentificationDraft,
  getDomainsFilePath,
  hasIdentifiedDomains,
  loadDomainsFile,
  parseAndNormalizeDomainsResponse,
  saveDomainsFile,
  WorkspaceDomainSkeleton,
} from './domainIdentifierService';
import { parseAgyModelsOutput, parseAgyStreamJsonOutput } from './llmBridgeService';
import {
  groupModelsByReasoningEffort,
  resolveBestEffortVariant,
} from '../webview/domain/modelEffortGrouping';

function withTempWorkspace(fn: (root: string) => void | Promise<void>) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ce-domains-test-'));
  return Promise.resolve(fn(dir)).finally(() => {
    fs.rmSync(dir, { recursive: true, force: true });
  });
}

test('hasIdentifiedDomains & loadDomainsFile: empty when .ce/domains.json does not exist', async () => {
  await withTempWorkspace((root) => {
    assert.equal(hasIdentifiedDomains(root), false);
    const loaded = loadDomainsFile(root);
    assert.deepEqual(loaded.domains, []);
    assert.deepEqual(loaded.overrides, {});
  });
});

test('parseAndNormalizeDomainsResponse: normalizes canonical project names, drops hallucinations, and builds server overrides', () => {
  const skeleton: WorkspaceDomainSkeleton = {
    workspaceName: 'payflow',
    isMonolith: false,
    projects: [
      { name: 'Checkout.Api', language: 'C#', endpoints: ['POST /api/checkout'] },
      { name: 'settlement-rs', language: 'Rust', databases: ['ledger'] },
      { name: 'BookingCore', language: 'Rust', databases: ['bookings'] },
    ],
    topologicalClusters: [{ name: 'billing', unitCount: 2, members: ['Checkout.Api', 'settlement-rs'] }],
    sourceFolders: [],
  };

  const llmOutput = [
    'Here is the domain breakdown:',
    '```json',
    JSON.stringify({
      domains: [
        {
          name: 'Billing & Settlement',
          displayName: 'Billing & Settlement',
          description: 'Checkout flows and net merchant settlement.',
          codicon: 'credit-card',
          projects: ['checkout.api', 'SETTLEMENT-RS', 'non-existent-hallucinated-service'],
        },
        {
          name: 'Reservations',
          displayName: 'Booking & Reservations',
          description: 'Core reservation lifecycle.',
          codicon: 'invalid-icon-name',
          projects: ['bookingcore'],
        },
      ],
    }),
    '```',
  ].join('\n');

  const cfg = parseAndNormalizeDomainsResponse(llmOutput, skeleton, 'copilot/gpt-4o');
  assert.equal(cfg.model, 'copilot/gpt-4o');
  assert.equal(cfg.domains.length, 2);

  assert.deepEqual(cfg.domains[0].projects, ['Checkout.Api', 'settlement-rs']);
  assert.equal(cfg.domains[0].codicon, 'credit-card');
  assert.equal(cfg.domains[1].codicon, 'symbol-namespace');
  assert.deepEqual(cfg.domains[1].projects, ['BookingCore']);

  // Exact canonical project names in overrides for ce-http-server (`ontology_api.rs`)
  assert.equal(cfg.overrides['Checkout.Api'], 'Billing & Settlement');
  assert.equal(cfg.overrides['settlement-rs'], 'Billing & Settlement');
  assert.equal(cfg.overrides['BookingCore'], 'Booking & Reservations');
  assert.equal(cfg.overrides['non-existent-hallucinated-service'], undefined);
});

test('monolith support: discoverSourceFolders + path-based domains roundtrip cleanly through .ce/domains.json', async () => {
  await withTempWorkspace((root) => {
    fs.mkdirSync(path.join(root, 'src', 'billing'), { recursive: true });
    fs.writeFileSync(path.join(root, 'src', 'billing', 'stripe.ts'), '// stub');
    fs.mkdirSync(path.join(root, 'src', 'crm'), { recursive: true });
    fs.writeFileSync(path.join(root, 'src', 'crm', 'leads.ts'), '// stub');
    fs.mkdirSync(path.join(root, 'node_modules', 'react'), { recursive: true });

    const folders = discoverSourceFolders(root);
    const paths = folders.map((f) => f.path);
    assert.ok(paths.includes('src/billing'));
    assert.ok(paths.includes('src/crm'));
    assert.ok(!paths.some((p) => p.includes('node_modules')));

    const skeleton: WorkspaceDomainSkeleton = {
      workspaceName: 'saas-monolith',
      isMonolith: true,
      projects: [{ name: 'saas-monolith', language: 'TypeScript' }],
      topologicalClusters: [],
      sourceFolders: folders,
    };

    const { payloadJson } = buildDomainIdentificationPrompt(skeleton);
    assert.ok(!payloadJson.includes('// stub')); // 0 source code lines

    const normalized = parseAndNormalizeDomainsResponse(
      JSON.stringify({
        domains: [
          {
            displayName: 'Billing',
            description: 'Stripe subscriptions.',
            paths: ['\\src\\billing\\', '../illegal-escape'],
          },
          {
            displayName: 'CRM Leads',
            description: 'Lead management.',
            paths: ['src/crm'],
          },
        ],
      }),
      skeleton
    );

    assert.equal(normalized.domains.length, 2);
    assert.deepEqual(normalized.domains[0].paths, ['src/billing']);
    assert.equal(normalized.overrides['src/billing'], 'Billing');

    saveDomainsFile(root, normalized);
    assert.equal(hasIdentifiedDomains(root), true);
    assert.ok(fs.existsSync(getDomainsFilePath(root)));

    const reloaded = loadDomainsFile(root);
    assert.equal(reloaded.domains.length, 2);
    assert.deepEqual(reloaded.domains[0].paths, ['src/billing']);

    clearDomainsFile(root);
    assert.equal(hasIdentifiedDomains(root), false);
  });
});

test('collectDomainSkeleton: aggregates endpoints, databases, clusters and filters test projects', async () => {
  await withTempWorkspace(async (root) => {
    const mockTransport = {
      async get<T>(endpoint: string): Promise<T> {
        if (endpoint === '/api/projects') {
          return ['Orders.Api', 'Orders.Tests', 'Payments.Worker', ' Billing.Core '] as unknown as T;
        }
        if (endpoint.startsWith('/api/nodes?kind=Project')) {
          return {
            nodes: [
              { name: 'Orders.Api', filePath: 'services\\orders\\Orders.Api.csproj' },
              { name: 'Orders.Tests', properties: { is_test: 'true' } },
            ],
          } as unknown as T;
        }
        if (endpoint === '/api/ontology/services') {
          return [
            { serviceName: 'Orders.Api', kind: 'Service', language: 'C#' },
            { serviceName: 'Payments.Worker', kind: 'Worker', language: 'C#' },
          ] as unknown as T;
        }
        if (endpoint === '/api/clusters') {
          return {
            clusters: [{ name: 'orders', unit_count: 2, members: ['Orders.Api', 'Billing.Core'] }],
          } as unknown as T;
        }
        if (endpoint === '/api/catalog/entrypoints') {
          return {
            items: [{ serviceName: 'Orders.Api', route: 'POST /api/orders' }],
          } as unknown as T;
        }
        if (endpoint === '/api/catalog/databases') {
          return {
            items: [{ serviceName: 'Orders.Api', name: 'orders_db' }],
          } as unknown as T;
        }
        return {} as T;
      },
    };

    const sk = await collectDomainSkeleton(mockTransport as any, root);
    assert.equal(sk.isMonolith, false);
    const orders = sk.projects.find((p) => p.name === 'Orders.Api');
    assert.ok(orders);
    assert.equal(orders.path, 'services/orders/Orders.Api.csproj');
    assert.deepEqual(orders.endpoints, ['POST /api/orders']);
    assert.deepEqual(orders.databases, ['orders_db']);

    const testsProj = sk.projects.find((p) => p.name === 'Orders.Tests');
    assert.equal(testsProj?.isTest, true);

    const { payloadJson, systemPrompt, userPrompt } = buildDomainIdentificationPrompt(sk);
    // Local validation snapshot excludes test projects, while outgoing LLM prompt contains 0 JSON dumps and instructs MCP usage
    assert.ok(!payloadJson.includes('Orders.Tests'));
    assert.ok(payloadJson.includes('Orders.Api'));
    assert.ok(!userPrompt.includes('Orders.Api'));
    assert.ok(systemPrompt.includes('get_architecture_map'));
    assert.ok(systemPrompt.includes('execute_custom_read_cypher'));
    assert.ok(Buffer.byteLength(`${systemPrompt}\n${userPrompt}`, 'utf8') < 3000);
  });
});

test('studio view workflow: executeDomainIdentificationDraft streams stages and buildDomainsConfigFromEditedList rebuilds overrides', async () => {
  const skeleton: WorkspaceDomainSkeleton = {
    workspaceName: 'commerce',
    isMonolith: false,
    projects: [
      { name: 'Orders.Api', language: 'C#' },
      { name: 'Billing.Worker', language: 'C#' },
    ],
    topologicalClusters: [],
    sourceFolders: [],
  };

  const stages: string[] = [];
  const fakeBridge = {
    async sendPrompt(params: { prompt: string; systemPrompt?: string }) {
      assert.ok(params.prompt.includes('Use max 3 domains'));
      return JSON.stringify({
        domains: [
          {
            name: 'Orders',
            displayName: 'Orders Domain',
            description: 'Order processing.',
            codicon: 'package',
            projects: ['Orders.Api'],
          },
          {
            name: 'Billing',
            displayName: 'Billing Domain',
            description: 'Invoices.',
            codicon: 'credit-card',
            projects: ['Billing.Worker'],
          },
        ],
      });
    },
  };

  const draft = await executeDomainIdentificationDraft({
    skeleton,
    customHint: 'Use max 3 domains',
    llmBridge: fakeBridge as any,
    modelLabel: 'copilot/gpt-4o',
    onStage: (st) => stages.push(st),
  });

  assert.deepEqual(stages, ['prompt_built', 'calling_llm', 'validating']);
  assert.equal(draft.draftConfig.domains.length, 2);

  // User edits domain title and moves Billing.Worker into Orders Domain in UI
  const edited = buildDomainsConfigFromEditedList(
    [
      {
        ...draft.draftConfig.domains[0],
        displayName: 'Unified Commerce',
        projects: ['Orders.Api', 'Billing.Worker'],
      },
    ],
    'copilot/gpt-4o'
  );
  assert.equal(edited.domains.length, 1);
  assert.equal(edited.overrides['Orders.Api'], 'Unified Commerce');
  assert.equal(edited.overrides['Billing.Worker'], 'Unified Commerce');
});

test('parseAgyModelsOutput: parses agy models TSV output and prioritizes balanced default models over xhigh/orchestrator', () => {
  const sample = [
    'Fetching available models...',
    'gemini-4-neon-xhigh\tGemini Neon (XHigh)',
    'gemini-pro-orchestrator-neon\tOrchestrator (Neon)',
    'gemini-4-carbon-medium\tGemini Carbon (Medium)',
    'claude-sonnet-5-5-medium\tClaude Sonnet 5.5 (Medium)',
  ].join('\n');

  const models = parseAgyModelsOutput(sample);
  assert.equal(models.length, 4);
  assert.equal(models[0].id, 'agy:gemini-4-carbon-medium');
  assert.equal(models[0].name, 'Gemini Carbon (Medium)');
  assert.equal(models[0].vendor, 'Antigravity');
  assert.equal(models[1].id, 'agy:claude-sonnet-5-5-medium');
});

test('parseAgyStreamJsonOutput: extracts response from NDJSON result and surfaces ERROR status cleanly', () => {
  const okStream = [
    JSON.stringify({ event: 'init', conversation_id: 'c1', init: { cwd: '/tmp' } }),
    JSON.stringify({
      event: 'step_update',
      step_update: { step_type: 'agent_response', state: 'ACTIVE', text_delta: '{"domains":' },
    }),
    JSON.stringify({
      event: 'step_update',
      step_update: { step_type: 'agent_response', state: 'DONE', text_delta: '[]}\n' },
    }),
    JSON.stringify({
      event: 'result',
      result: { conversation_id: 'c1', status: 'SUCCESS', response: '{"domains":[]}\n' },
    }),
  ].join('\n');

  const parsedOk = parseAgyStreamJsonOutput(okStream);
  assert.equal(parsedOk.status, 'SUCCESS');
  assert.equal(parsedOk.response, '{"domains":[]}');
  assert.equal(parsedOk.error, undefined);

  const errStream = JSON.stringify({
    event: 'result',
    result: { conversation_id: '', status: 'ERROR', response: '', error: 'quota exceeded' },
  });
  const parsedErr = parseAgyStreamJsonOutput(errStream);
  assert.equal(parsedErr.status, 'ERROR');
  assert.equal(parsedErr.error, 'quota exceeded');
});

test('LlmBridgeService Integrated Terminal runner: executes generated terminal script, streams UTF-8, and handles terminal close cancellation', async () => {
  // eslint-disable-next-line @typescript-eslint/no-require-imports
  const Module = require('node:module');
  // eslint-disable-next-line @typescript-eslint/no-require-imports
  const cp = require('node:child_process');
  const origLoad = Module._load;

  const closeListeners: Array<(t: unknown) => void> = [];
  let createdCount = 0;

  const vscodeMock = {
    lm: { selectChatModels: async () => [] },
    workspace: {
      workspaceFolders: [],
      getConfiguration: () => ({ get: (_k: string, d: unknown) => d }),
    },
    window: {
      onDidCloseTerminal: (cb: (t: unknown) => void) => {
        closeListeners.push(cb);
        return {
          dispose: () => {
            const idx = closeListeners.indexOf(cb);
            if (idx >= 0) closeListeners.splice(idx, 1);
          },
        };
      },
      createTerminal: (opts: { shellPath: string; shellArgs: string[]; cwd?: string }) => {
        createdCount++;
        const termObj: { exitStatus?: { code: number }; show: () => void; dispose: () => void } = {
          exitStatus: undefined,
          show: () => {},
          dispose: () => {
            try {
              child.kill();
            } catch {}
          },
        };
        const child = cp.spawn(opts.shellPath, opts.shellArgs, {
          cwd: opts.cwd || os.tmpdir(),
          windowsHide: true,
          stdio: 'ignore',
        });
        child.on('close', (code: number | null) => {
          termObj.exitStatus = { code: code ?? 1 };
          for (const cb of [...closeListeners]) cb(termObj);
        });
        return termObj;
      },
    },
  };

  Module._load = (req: string, parent: unknown, isMain: boolean) =>
    req === 'vscode' ? vscodeMock : origLoad(req, parent, isMain);

  try {
    // eslint-disable-next-line @typescript-eslint/no-require-imports
    const { LlmBridgeService } = require('./llmBridgeService');
    const svc = LlmBridgeService.getInstance() as any;

    const fakeAgyScript = [
      "let d='';",
      "process.stdin.setEncoding('utf8');",
      "process.stdin.on('data', c => d += c);",
      "process.stdin.on('end', () => {",
      "  const req = JSON.parse(d.trim());",
      "  const ok = req.message.content.includes('Русский');",
      "  console.log(JSON.stringify({ event: 'result', result: { status: 'SUCCESS', response: JSON.stringify({ ok }) } }));",
      '});',
    ].join('');

    const res = await svc.runCliInIntegratedTerminal({
      label: 'Test Model',
      command: process.execPath,
      args: ['-e', fakeAgyScript],
      stdinText: `${JSON.stringify({ event: 'user', message: { content: 'Проверка Русский' } })}\n`,
      timeoutMs: 15_000,
    });

    assert.equal(createdCount, 1);
    assert.equal(res.code, 0);
    const parsed = parseAgyStreamJsonOutput(res.stdout);
    assert.equal(parsed.response, '{"ok":true}');
  } finally {
    Module._load = origLoad;
  }
});

test('groupModelsByReasoningEffort & resolveBestEffortVariant: splits base models and reasoning levels cleanly', () => {
  const flat = [
    { key: 'agy:gemini-4-carbon-medium', modelId: 'agy:gemini-4-carbon-medium', rawName: 'Gemini Carbon (Medium)', vendor: 'Antigravity', provider: 'builtin' },
    { key: 'agy:gemini-4-carbon-low', modelId: 'agy:gemini-4-carbon-low', rawName: 'Gemini Carbon (Low)', vendor: 'Antigravity', provider: 'builtin' },
    { key: 'agy:gemini-4-carbon-high', modelId: 'agy:gemini-4-carbon-high', rawName: 'Gemini Carbon (High)', vendor: 'Antigravity', provider: 'builtin' },
    { key: 'agy:gemini-4-hydrogen-low', modelId: 'agy:gemini-4-hydrogen-low', rawName: 'Gemini Hydrogen (Low)', vendor: 'Antigravity', provider: 'builtin' },
    { key: 'agy:gemini-4-hydrogen-medium', modelId: 'agy:gemini-4-hydrogen-medium', rawName: 'Gemini Hydrogen (Medium)', vendor: 'Antigravity', provider: 'builtin' },
    { key: 'agy:gemini-4-hydrogen-high', modelId: 'agy:gemini-4-hydrogen-high', rawName: 'Gemini Hydrogen (High)', vendor: 'Antigravity', provider: 'builtin' },
    { key: 'agy:gemini-4-hydrogen-xhigh', modelId: 'agy:gemini-4-hydrogen-xhigh', rawName: 'Gemini Hydrogen (XHigh)', vendor: 'Antigravity', provider: 'builtin' },
    { key: 'agy:gemini-pro-orchestrator', modelId: 'agy:gemini-pro-orchestrator', rawName: 'Orchestrator (Carbon)', vendor: 'Antigravity', provider: 'builtin' },
    { key: 'agy:gemini-pro-orchestrator-neon', modelId: 'agy:gemini-pro-orchestrator-neon', rawName: 'Orchestrator (Neon)', vendor: 'Antigravity', provider: 'builtin' },
  ];

  const families = groupModelsByReasoningEffort(flat);
  assert.equal(families.length, 4);

  const carbon = families[0];
  assert.equal(carbon.displayLabel, 'Gemini Carbon (Antigravity)');
  assert.equal(carbon.hasMultipleEfforts, true);
  assert.deepEqual(
    carbon.variants.map((v) => v.effort),
    ['low', 'medium', 'high']
  );

  const hydrogen = families[1];
  assert.deepEqual(
    hydrogen.variants.map((v) => v.effort),
    ['low', 'medium', 'high', 'xhigh']
  );

  // Orchestrator (Carbon) & Orchestrator (Neon) stay distinct fixed-effort models
  assert.equal(families[2].displayLabel, 'Orchestrator (Carbon) (Antigravity)');
  assert.equal(families[2].hasMultipleEfforts, false);
  assert.equal(families[3].displayLabel, 'Orchestrator (Neon) (Antigravity)');

  // Sticky effort preservation & XHigh -> High clamping
  assert.equal(resolveBestEffortVariant(carbon, 'high').key, 'agy:gemini-4-carbon-high');
  assert.equal(resolveBestEffortVariant(carbon, 'xhigh').key, 'agy:gemini-4-carbon-high');
  assert.equal(resolveBestEffortVariant(carbon, 'default').key, 'agy:gemini-4-carbon-medium');
});
