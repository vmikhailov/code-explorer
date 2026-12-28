import type * as vscodeTypes from 'vscode';
import * as cp from 'child_process';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { findInPath, getExecutableName } from '../binaryManager';
import * as readline from 'readline';

export type AiProvider = 'builtin' | 'openai';

export interface ProviderBackendStatus {
  id: 'vscode_lm' | 'agy' | 'claude' | 'codex' | 'openai';
  name: string;
  available: boolean;
  modelCount: number;
  detail: string;
}

export const DOMAIN_MCP_SERVER_NAME = 'ce_domains';

export const DOMAIN_MCP_ENABLED_TOOLS = [
  'get_architecture_map',
  'get_workspace_clusters',
  'get_service_contracts',
  'get_project_dependencies',
  'execute_custom_read_cypher',
  'get_taxonomy',
] as const;

export interface McpWorkspaceContext {
  workspaceRoot: string;
  extensionRoot?: string;
  enabledTools?: readonly string[];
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

const SECRET_KEY_AI_API_KEY = 'codeExplorer.ai.apiKey';

const VSCODE_MODULE_ID = 'vscode';

const ANTIGRAVITY_STATIC_MODELS: Array<{ id: string; name: string }> = [
  { id: 'gemini-4-carbon-medium', name: 'Gemini Carbon (Medium)' },
  { id: 'gemini-4-carbon-low', name: 'Gemini Carbon (Low)' },
  { id: 'gemini-4-carbon-high', name: 'Gemini Carbon (High)' },
  { id: 'gemini-4-hydrogen-medium', name: 'Gemini Hydrogen (Medium)' },
  { id: 'gemini-4-hydrogen-low', name: 'Gemini Hydrogen (Low)' },
  { id: 'gemini-4-hydrogen-high', name: 'Gemini Hydrogen (High)' },
  { id: 'gemini-4-hydrogen-xhigh', name: 'Gemini Hydrogen (XHigh)' },
  { id: 'claude-sonnet-5-5-medium', name: 'Claude Sonnet 5.5 (Medium)' },
  { id: 'claude-sonnet-5-5-low', name: 'Claude Sonnet 5.5 (Low)' },
  { id: 'claude-sonnet-5-5-high', name: 'Claude Sonnet 5.5 (High)' },
  { id: 'claude-opus-5-5-medium', name: 'Claude Opus 5.5 (Medium)' },
  { id: 'claude-opus-5-5-low', name: 'Claude Opus 5.5 (Low)' },
  { id: 'claude-opus-5-5-high', name: 'Claude Opus 5.5 (High)' },
  { id: 'gemini-4-neon-medium', name: 'Gemini Neon (Medium)' },
  { id: 'gemini-4-neon-low', name: 'Gemini Neon (Low)' },
  { id: 'gemini-4-neon-high', name: 'Gemini Neon (High)' },
  { id: 'gemini-4-neon-xhigh', name: 'Gemini Neon (XHigh)' },
  { id: 'gemini-helium-medium', name: 'Gemini Helium (Medium)' },
  { id: 'gemini-helium-low', name: 'Gemini Helium (Low)' },
  { id: 'gemini-helium-high', name: 'Gemini Helium (High)' },
  { id: 'gemini-helium-xhigh', name: 'Gemini Helium (XHigh)' },
  { id: 'gemini-pro-orchestrator', name: 'Orchestrator (Carbon)' },
  { id: 'gemini-pro-orchestrator-neon', name: 'Orchestrator (Neon)' },
  { id: 'default', name: 'Antigravity CLI Active Default' },
];

function getVsCode(): typeof vscodeTypes {
  // Lazy require so pure parser/discovery helpers can run in Node unit tests (`--external:vscode`).
  // eslint-disable-next-line @typescript-eslint/no-require-imports
  return require(VSCODE_MODULE_ID) as typeof vscodeTypes;
}

/**
 * Parses `agy models` stdout (`<model_id>\t<Display Name>`) into `ModelDescriptor` items,
 * ordering balanced default models (`carbon-medium`, `hydrogen-medium`, `sonnet-*-medium`) first
 * when choosing a default so users don't unintentionally burn XHigh/Orchestrator quota.
 */
export function parseAgyModelsOutput(stdout: string): ModelDescriptor[] {
  const results: ModelDescriptor[] = [];
  const lines = String(stdout || '').split(/\r?\n/);

  for (const rawLine of lines) {
    const line = rawLine.trim();
    if (!line || line.startsWith('Fetching ') || line.startsWith('Error:')) {
      continue;
    }
    const tabIdx = line.indexOf('\t');
    let modelId = '';
    let displayName = '';
    if (tabIdx > 0) {
      modelId = line.slice(0, tabIdx).trim();
      displayName = line.slice(tabIdx + 1).trim();
    } else {
      const parts = line.split(/\s{2,}/);
      modelId = (parts[0] || '').trim();
      displayName = (parts[1] || parts[0] || '').trim();
    }
    if (!modelId || /\s/.test(modelId)) {
      continue;
    }
    results.push({
      id: `agy:${modelId}`,
      name: displayName || modelId,
      vendor: 'Antigravity',
      family: modelId,
      provider: 'builtin',
      description: 'Google Antigravity unified auth (agy CLI) - 0 MB download',
    });
  }

  const defaultRank = (m: ModelDescriptor): number => {
    const f = m.family.toLowerCase();
    if (f === 'gemini-4-carbon-medium') return 0;
    if (f === 'gemini-4-hydrogen-medium') return 1;
    if (f.includes('sonnet') && f.endsWith('-medium')) return 2;
    if (f === 'gemini-4-neon-medium') return 3;
    if (f.includes('orchestrator') || f.endsWith('-xhigh')) return 20;
    return 10;
  };

  return results.sort((a, b) => defaultRank(a) - defaultRank(b));
}

/**
 * Parses NDJSON output from `agy --input-format stream-json --output-format stream-json`.
 * Extracts the terminal `result.response` (or falls back to concatenated `agent_response`
 * `text_delta` chunks) and surfaces explicit `status !== 'SUCCESS'` errors.
 */
export function parseAgyStreamJsonOutput(stdout: string): {
  response: string;
  status?: string;
  error?: string;
} {
  let deltaAcc = '';
  const lines = String(stdout || '').split(/\r?\n/);
  for (const raw of lines) {
    const line = raw.trim();
    if (!line || !line.startsWith('{')) continue;
    try {
      const ev = JSON.parse(line);
      if (
        ev?.event === 'step_update' &&
        ev.step_update?.step_type === 'agent_response' &&
        typeof ev.step_update.text_delta === 'string'
      ) {
        deltaAcc += ev.step_update.text_delta;
      } else if (ev?.event === 'result' && ev.result) {
        const status = typeof ev.result.status === 'string' ? ev.result.status : 'SUCCESS';
        if (status !== 'SUCCESS') {
          return {
            response: '',
            status,
            error:
              (typeof ev.result.error === 'string' && ev.result.error.trim()) ||
              `Antigravity CLI finished with status ${status}`,
          };
        }
        const resp =
          typeof ev.result.response === 'string' && ev.result.response.trim()
            ? ev.result.response.trim()
            : deltaAcc.trim();
        return { response: resp, status };
      }
    } catch {
      // ignore non-JSON line
    }
  }
  return { response: deltaAcc.trim() || String(stdout || '').trim() };
}

export function resolveAgyCliBinary(): string | null {
  const isWin = process.platform === 'win32';
  const exe = isWin ? 'agy.exe' : 'agy';
  const home = os.homedir();

  const candidates: Array<string | null> = [
    ...findInPath('agy'),
    path.join(home, '.gemini', 'bin', exe),
    ...(isWin && process.env.LOCALAPPDATA
      ? [
          path.join(process.env.LOCALAPPDATA, 'Programs', 'Antigravity', 'bin', exe),
          path.join(process.env.LOCALAPPDATA, 'Programs', 'Antigravity IDE', 'bin', exe),
        ]
      : [
          '/opt/homebrew/bin/agy',
          '/usr/local/bin/agy',
          path.join(home, '.local', 'bin', 'agy'),
        ]),
  ];

  for (const c of candidates) {
    if (c && fs.existsSync(c)) {
      return c;
    }
  }
  return null;
}

export function resolveClaudeCliBinary(): string | null {
  const isWin = process.platform === 'win32';
  const home = os.homedir();
  const candidates: Array<string | null> = [
    ...findInPath('claude'),
    path.join(home, '.local', 'bin', isWin ? 'claude.exe' : 'claude'),
    ...(isWin
      ? [
          process.env.APPDATA ? path.join(process.env.APPDATA, 'npm', 'claude.cmd') : null,
          process.env.LOCALAPPDATA
            ? path.join(process.env.LOCALAPPDATA, 'Programs', 'claude', 'claude.exe')
            : null,
        ]
      : ['/opt/homebrew/bin/claude', '/usr/local/bin/claude']),
  ];
  for (const c of candidates) {
    if (c && fs.existsSync(c)) {
      return c;
    }
  }
  return null;
}

export function resolveCodexCliBinary(): string | null {
  for (const fromPath of findInPath('codex')) {
    if (fromPath && fs.existsSync(fromPath)) {
      return fromPath;
    }
  }

  const isWin = process.platform === 'win32';
  const home = os.homedir();
  const directCandidates = isWin
    ? [process.env.APPDATA ? path.join(process.env.APPDATA, 'npm', 'codex.cmd') : null]
    : ['/opt/homebrew/bin/codex', '/usr/local/bin/codex', path.join(home, '.local', 'bin', 'codex')];

  for (const c of directCandidates) {
    if (c && fs.existsSync(c)) {
      return c;
    }
  }

  // Also check OpenAI Codex VS Code extension bundle (`~/.vscode/extensions/openai.chatgpt-*/bin/<platform>/codex`)
  const archDir =
    process.platform === 'win32'
      ? 'windows-x86_64'
      : process.platform === 'darwin'
        ? process.arch === 'arm64'
          ? 'macos-aarch64'
          : 'macos-x86_64'
        : 'linux-x86_64';
  const binName = isWin ? 'codex.exe' : 'codex';

  for (const extRoot of [
    path.join(home, '.vscode', 'extensions'),
    path.join(home, '.antigravity-ide', 'extensions'),
  ]) {
    try {
      if (!fs.existsSync(extRoot)) continue;
      const dirs = fs
        .readdirSync(extRoot)
        .filter((d) => d.startsWith('openai.chatgpt-'))
        .sort()
        .reverse();
      for (const d of dirs) {
        const candidate = path.join(extRoot, d, 'bin', archDir, binName);
        if (fs.existsSync(candidate)) {
          return candidate;
        }
      }
    } catch {
      // ignore unreadable extension dir
    }
  }

  return null;
}

export function resolveCodeExplorerCliBinary(mcpContext?: McpWorkspaceContext): string | null {
  const exe = getExecutableName('ce');
  const candidates: Array<string | null> = [];

  if (process.env.CE_EXECUTABLE?.trim()) {
    candidates.push(process.env.CE_EXECUTABLE.trim());
  }

  try {
    const vscode = getVsCode();
    const custom = vscode.workspace
      .getConfiguration('codeExplorer')
      .get<string>('executablePath', '')
      ?.trim();
    if (custom) {
      candidates.push(
        path.isAbsolute(custom) || !mcpContext?.workspaceRoot
          ? custom
          : path.resolve(mcpContext.workspaceRoot, custom)
      );
    }
  } catch {
    // headless test mode without vscode
  }

  if (mcpContext?.extensionRoot) {
    candidates.push(path.join(mcpContext.extensionRoot, 'bin', exe));
  }

  const home = os.homedir();
  if (process.platform === 'win32' && process.env.LOCALAPPDATA) {
    candidates.push(path.join(process.env.LOCALAPPDATA, 'CodeExplorer', 'bin', exe));
  } else {
    candidates.push(path.join(home, '.local', 'bin', exe));
  }
  candidates.push(...findInPath('ce'));

  for (const c of candidates) {
    if (c && fs.existsSync(c)) {
      return c;
    }
  }
  return null;
}

interface McpToolDef {
  name: string;
  description?: string;
  inputSchema?: Record<string, unknown>;
}

/**
 * Lightweight in-process stdio JSON-RPC 2.0 client for `ce mcp -q --workspace <root>`.
 * Used by `vscode.lm` and OpenAI/Ollama HTTP providers so non-CLI models also query
 * CodeExplorer MCP tools directly instead of receiving static JSON dumps.
 */
class CodeExplorerMcpClient {
  private child: cp.ChildProcessWithoutNullStreams;
  private nextId = 1;
  private pending = new Map<
    number,
    { resolve: (val: any) => void; reject: (err: Error) => void; timer: NodeJS.Timeout }
  >();

  constructor(ceBin: string, workspaceRoot: string) {
    this.child = cp.spawn(ceBin, ['mcp', '-q', '--workspace', workspaceRoot], {
      cwd: workspaceRoot,
      windowsHide: true,
      stdio: ['pipe', 'pipe', 'pipe'],
    });

    const rl = readline.createInterface({ input: this.child.stdout });
    rl.on('line', (line) => {
      const trimmed = line.trim();
      if (!trimmed.startsWith('{')) return;
      try {
        const msg = JSON.parse(trimmed);
        if (typeof msg.id === 'number' && this.pending.has(msg.id)) {
          const entry = this.pending.get(msg.id)!;
          this.pending.delete(msg.id);
          clearTimeout(entry.timer);
          if (msg.error) {
            entry.reject(new Error(msg.error.message || JSON.stringify(msg.error)));
          } else {
            entry.resolve(msg.result);
          }
        }
      } catch {
        // ignore non-JSON lines
      }
    });

    this.child.on('exit', () => {
      for (const [, entry] of this.pending) {
        clearTimeout(entry.timer);
        entry.reject(new Error('CodeExplorer MCP server exited unexpectedly.'));
      }
      this.pending.clear();
    });
  }

  private request(method: string, params: Record<string, unknown> = {}, timeoutMs = 30_000): Promise<any> {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new Error(`MCP request ${method} timed out.`));
      }, timeoutMs);
      this.pending.set(id, { resolve, reject, timer });
      this.child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`);
    });
  }

  public async initialize(): Promise<void> {
    await this.request('initialize', {
      protocolVersion: '2024-11-05',
      capabilities: {},
      clientInfo: { name: 'code-explorer-vscode', version: '2.4.4' },
    });
    this.child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' })}\n`);
  }

  public async listTools(allowNames?: readonly string[]): Promise<McpToolDef[]> {
    const res = await this.request('tools/list', {});
    const all: McpToolDef[] = Array.isArray(res?.tools) ? res.tools : [];
    if (!allowNames || allowNames.length === 0) return all;
    const allow = new Set(allowNames);
    return all.filter((t) => allow.has(t.name));
  }

  public async callTool(name: string, args: Record<string, unknown> = {}): Promise<string> {
    const res = await this.request('tools/call', { name, arguments: args }, 60_000);
    const content = Array.isArray(res?.content) ? res.content : [];
    return content
      .map((c: any) => (typeof c?.text === 'string' ? c.text : JSON.stringify(c)))
      .join('\n');
  }

  public dispose(): void {
    for (const [, entry] of this.pending) {
      clearTimeout(entry.timer);
    }
    this.pending.clear();
    try {
      this.child.stdin.end();
      this.child.kill();
    } catch {}
  }
}

function spawnProcessCollect(params: {
  command: string;
  args: string[];
  stdinText?: string;
  timeoutMs?: number;
  token?: vscodeTypes.CancellationToken;
}): Promise<{ code: number | null; stdout: string; stderr: string }> {
  const { command, args, stdinText, timeoutMs = 120_000, token } = params;
  const useShell =
    process.platform === 'win32' && /\.(cmd|bat)$/i.test(command);

  return new Promise((resolve, reject) => {
    const child = cp.spawn(command, args, {
      cwd: os.tmpdir(),
      shell: useShell,
      windowsHide: true,
      stdio: ['pipe', 'pipe', 'pipe'],
      env: {
        ...process.env,
        AGY_CLI_DISABLE_AUTO_UPDATE: 'true',
        DISABLE_AUTOUPDATER: '1',
      },
    });

    let stdout = '';
    let stderr = '';
    let finished = false;

    const timer = setTimeout(() => {
      if (finished) return;
      finished = true;
      try {
        child.kill();
      } catch {}
      reject(new Error(`AI CLI timed out after ${Math.round(timeoutMs / 1000)}s.`));
    }, timeoutMs);

    const cancelDisp = token?.onCancellationRequested(() => {
      if (finished) return;
      finished = true;
      clearTimeout(timer);
      try {
        child.kill();
      } catch {}
      reject(new Error('Cancelled by user.'));
    });

    child.stdout.on('data', (chunk) => {
      stdout += String(chunk);
    });
    child.stderr.on('data', (chunk) => {
      stderr += String(chunk);
    });

    child.on('error', (err) => {
      if (finished) return;
      finished = true;
      clearTimeout(timer);
      cancelDisp?.dispose();
      reject(err);
    });

    child.on('close', (code) => {
      if (finished) return;
      finished = true;
      clearTimeout(timer);
      cancelDisp?.dispose();
      resolve({ code, stdout, stderr });
    });

    if (stdinText !== undefined) {
      try {
        child.stdin.write(stdinText);
      } catch {}
    }
    try {
      child.stdin.end();
    } catch {}
  });
}

export class LlmBridgeService {
  private static instance: LlmBridgeService;
  private activeCliTerminal: vscodeTypes.Terminal | null = null;
  private secrets: vscodeTypes.SecretStorage | null = null;
  private cachedApiKey = '';
  private secretsLoaded = false;

  private constructor() {}

  public static getInstance(): LlmBridgeService {
    if (!LlmBridgeService.instance) {
      LlmBridgeService.instance = new LlmBridgeService();
    }
    return LlmBridgeService.instance;
  }

  /**
   * Binds VS Code SecretStorage for API keys and migrates any legacy plaintext
   * `codeExplorer.ai.apiKey` setting into SecretStorage.
   */
  public async initialize(secrets: vscodeTypes.SecretStorage): Promise<void> {
    this.secrets = secrets;
    try {
      const stored = (await secrets.get(SECRET_KEY_AI_API_KEY)) || '';
      const vscode = getVsCode();
      const config = vscode.workspace.getConfiguration('codeExplorer');
      const legacyKey = config.get<string>('ai.apiKey', '').trim();

      if (!stored && legacyKey) {
        await secrets.store(SECRET_KEY_AI_API_KEY, legacyKey);
        this.cachedApiKey = legacyKey;
        try {
          await config.update('ai.apiKey', undefined, vscode.ConfigurationTarget.Global);
        } catch {
          // Non-fatal if workspace-level override exists
        }
      } else {
        this.cachedApiKey = stored;
      }
      this.secretsLoaded = true;
    } catch {
      this.secretsLoaded = true;
    }
  }

  public revealTerminal(): void {
    if (this.activeCliTerminal) {
      this.activeCliTerminal.show(false);
      return;
    }
    try {
      const vscode = getVsCode();
      vscode.commands.executeCommand('workbench.action.terminal.focus');
    } catch {
      // ignore
    }
  }

  public getSettings(): AiSettings {
    const vscode = getVsCode();
    const config = vscode.workspace.getConfiguration('codeExplorer');
    const rawProvider = config.get<string>('ai.provider', 'builtin');
    const provider: AiProvider = rawProvider === 'openai' ? 'openai' : 'builtin';
    const legacyKey = config.get<string>('ai.apiKey', '').trim();
    const apiKey = this.cachedApiKey || legacyKey;
    return {
      provider,
      model: config.get<string>('ai.model', ''),
      endpoint: config.get<string>('ai.endpoint', 'http://localhost:11434/v1'),
      apiKey,
      hasApiKey: Boolean(apiKey),
    };
  }

  /**
   * Returns settings safe to send to webviews (masks raw API key while preserving `hasApiKey`).
   */
  public async getPublicSettings(): Promise<AiSettings> {
    if (this.secrets && !this.secretsLoaded) {
      await this.initialize(this.secrets);
    }
    const s = this.getSettings();
    return {
      provider: s.provider,
      model: s.model,
      endpoint: s.endpoint,
      apiKey: '',
      hasApiKey: Boolean(s.apiKey),
    };
  }

  public async saveSettings(settings: Partial<AiSettings>): Promise<void> {
    const vscode = getVsCode();
    const config = vscode.workspace.getConfiguration('codeExplorer');
    if (settings.provider !== undefined) {
      const provider: AiProvider = settings.provider === 'openai' ? 'openai' : 'builtin';
      await config.update('ai.provider', provider, vscode.ConfigurationTarget.Global);
    }
    if (settings.model !== undefined) {
      await config.update('ai.model', settings.model, vscode.ConfigurationTarget.Global);
    }
    if (settings.endpoint !== undefined) {
      await config.update('ai.endpoint', settings.endpoint, vscode.ConfigurationTarget.Global);
    }
    if (settings.clearApiKey) {
      this.cachedApiKey = '';
      if (this.secrets) {
        await this.secrets.delete(SECRET_KEY_AI_API_KEY);
      }
      await config.update('ai.apiKey', undefined, vscode.ConfigurationTarget.Global);
    } else if (settings.apiKey !== undefined && settings.apiKey.trim().length > 0) {
      const cleanKey = settings.apiKey.trim();
      this.cachedApiKey = cleanKey;
      if (this.secrets) {
        await this.secrets.store(SECRET_KEY_AI_API_KEY, cleanKey);
        await config.update('ai.apiKey', undefined, vscode.ConfigurationTarget.Global);
      } else {
        await config.update('ai.apiKey', cleanKey, vscode.ConfigurationTarget.Global);
      }
    }
  }

  private discoverAgyCliModels(): ModelDescriptor[] {
    const agyBin = resolveAgyCliBinary();
    if (!agyBin) {
      return [];
    }
    // Zero background cp.spawn here: spawning `agy.exe` outside a ConPTY on Windows
    // causes Go's internal `agy server` starter (`HideWindow: true` without `CREATE_NO_WINDOW`)
    // to flash an external console window. Static catalog discovery is instant (<1ms) and window-free.
    return ANTIGRAVITY_STATIC_MODELS.map((m) => ({
      id: `agy:${m.id}`,
      name: m.name,
      vendor: 'Antigravity',
      family: m.id,
      provider: 'builtin' as const,
      description: 'Runs in VS Code Integrated Terminal (agy CLI)',
    }));
  }

  /**
   * Fetches available model IDs from an OpenAI-compatible `/models` endpoint.
   */
  public async fetchExternalModels(
    endpoint: string,
    apiKey?: string,
    timeoutMs = 3500
  ): Promise<{ models: ModelDescriptor[]; error?: string }> {
    const cleanEp = String(endpoint || '').trim().replace(/\/$/, '');
    if (!cleanEp) {
      return { models: [], error: 'Endpoint URL is empty.' };
    }
    const effectiveKey = apiKey?.trim() || this.getSettings().apiKey;
    try {
      const res = await fetch(`${cleanEp}/models`, {
        method: 'GET',
        headers: effectiveKey ? { Authorization: `Bearer ${effectiveKey}` } : {},
        signal: AbortSignal.timeout(timeoutMs),
      });
      if (!res.ok) {
        return { models: [], error: `HTTP ${res.status} from ${cleanEp}/models` };
      }
      const data = (await res.json()) as any;
      const list = Array.isArray(data?.data) ? data.data : Array.isArray(data?.models) ? data.models : [];
      const models: ModelDescriptor[] = [];
      for (const item of list) {
        const mId = item.id || item.name;
        if (mId) {
          models.push({
            id: mId,
            name: mId,
            vendor: 'OpenAI-Compatible',
            family: 'custom',
            provider: 'openai',
            description: `External endpoint (${cleanEp})`,
          });
        }
      }
      return { models };
    } catch (err: any) {
      return { models: [], error: err?.message || `Failed to connect to ${cleanEp}` };
    }
  }

  /**
   * Discovers all available models and backend readiness statuses across:
   * 1. VS Code Language Model API (`vscode.lm` — GitHub Copilot Chat)
   * 2. Google Antigravity unified auth (`agy` CLI)
   * 3. Local signed-in Claude Code CLI (`claude`) & OpenAI Codex CLI (`codex`)
   * 4. OpenAI / Ollama / LM Studio / Corporate HTTP endpoints
   */
  public async listAvailableModels(endpoint?: string, apiKey?: string): Promise<{
    builtinModels: ModelDescriptor[];
    externalModels: ModelDescriptor[];
    backends: ProviderBackendStatus[];
  }> {
    const vscode = getVsCode();
    const builtinModels: ModelDescriptor[] = [];
    const externalModels: ModelDescriptor[] = [];
    const backends: ProviderBackendStatus[] = [];

    // 1a. Native VS Code `vscode.lm` (GitHub Copilot Chat, etc.)
    let vsCodeLmCount = 0;
    try {
      const lm = (vscode as any).lm;
      if (lm && typeof lm.selectChatModels === 'function') {
        const models = await lm.selectChatModels();
        if (Array.isArray(models)) {
          for (const m of models) {
            builtinModels.push({
              id: m.id || m.name,
              name: m.name || m.id,
              vendor: m.vendor || 'IDE',
              family: m.family || 'chat',
              provider: 'builtin',
              description: `Built-in IDE model (${m.vendor || 'system'})`,
            });
            vsCodeLmCount++;
          }
        }
      }
    } catch (err: any) {
      console.warn('[LlmBridge] Failed discovering vscode.lm models:', err);
    }
    backends.push({
      id: 'vscode_lm',
      name: 'VS Code Copilot (vscode.lm)',
      available: vsCodeLmCount > 0,
      modelCount: vsCodeLmCount,
      detail: vsCodeLmCount > 0 ? `${vsCodeLmCount} chat model(s)` : 'Not signed in or unavailable',
    });

    // 1b. Google Antigravity unified auth (`agy` CLI — runs in VS Code Integrated Terminal)
    const agyModels = this.discoverAgyCliModels();
    builtinModels.push(...agyModels);
    backends.push({
      id: 'agy',
      name: 'Antigravity CLI (agy)',
      available: agyModels.length > 0,
      modelCount: agyModels.length,
      detail: agyModels.length > 0 ? `${agyModels.length} variants ready` : 'agy binary not found',
    });

    // 1c. Local signed-in Claude Code CLI (`claude`)
    const hasClaude = Boolean(resolveClaudeCliBinary());
    let claudeCount = 0;
    if (hasClaude) {
      for (const base of [
        { alias: 'sonnet', title: 'Claude Sonnet' },
        { alias: 'opus', title: 'Claude Opus' },
      ]) {
        for (const eff of [
          { key: 'medium', label: 'Medium' },
          { key: 'low', label: 'Low' },
          { key: 'high', label: 'High' },
          { key: 'xhigh', label: 'XHigh' },
        ]) {
          builtinModels.push({
            id: `claude:${base.alias}@${eff.key}`,
            name: `${base.title} (${eff.label})`,
            vendor: 'Claude CLI',
            family: base.alias,
            provider: 'builtin',
            description: 'Local Claude Code CLI (VS Code Integrated Terminal)',
          });
          claudeCount++;
        }
      }
    }
    backends.push({
      id: 'claude',
      name: 'Claude Code CLI',
      available: hasClaude,
      modelCount: claudeCount,
      detail: hasClaude ? 'claude CLI detected' : 'claude binary not found',
    });

    // 1d. Local signed-in OpenAI Codex CLI (`codex`)
    const hasCodex = Boolean(resolveCodexCliBinary());
    let codexCount = 0;
    if (hasCodex) {
      for (const eff of [
        { key: 'medium', label: 'Medium' },
        { key: 'low', label: 'Low' },
        { key: 'high', label: 'High' },
      ]) {
        builtinModels.push({
          id: `codex:default@${eff.key}`,
          name: `Codex (${eff.label})`,
          vendor: 'Codex CLI',
          family: 'codex',
          provider: 'builtin',
          description: 'Local OpenAI Codex CLI (VS Code Integrated Terminal)',
        });
        codexCount++;
      }
    }
    backends.push({
      id: 'codex',
      name: 'OpenAI Codex CLI',
      available: hasCodex,
      modelCount: codexCount,
      detail: hasCodex ? 'codex CLI detected' : 'codex binary not found',
    });

    // 2. OpenAI / Ollama / LM Studio / Corporate compatible endpoint
    const currentSettings = this.getSettings();
    const shouldProbeEndpoint =
      Boolean(endpoint) || currentSettings.provider === 'openai' || builtinModels.length === 0;
    const targetEndpoint = endpoint || currentSettings.endpoint;
    let openAiDetail = targetEndpoint ? `Configured (${targetEndpoint})` : 'Not configured';
    if (shouldProbeEndpoint && targetEndpoint) {
      const probeTimeoutMs = endpoint || currentSettings.provider === 'openai' ? 2500 : 600;
      const fetched = await this.fetchExternalModels(targetEndpoint, apiKey, probeTimeoutMs);
      externalModels.push(...fetched.models);
      if (fetched.models.length > 0) {
        openAiDetail = `${fetched.models.length} model(s) at ${targetEndpoint}`;
      } else if (fetched.error) {
        openAiDetail = `Offline (${targetEndpoint})`;
      }
    }
    backends.push({
      id: 'openai',
      name: 'OpenAI-Compatible API',
      available: externalModels.length > 0 || (currentSettings.provider === 'openai' && Boolean(targetEndpoint)),
      modelCount: externalModels.length,
      detail: openAiDetail,
    });

    return { builtinModels, externalModels, backends };
  }

  /**
   * Executes inference via the configured or specified provider.
   */
  public async sendPrompt(params: {
    prompt: string;
    systemPrompt?: string;
    overrideSettings?: Partial<AiSettings>;
    token?: vscodeTypes.CancellationToken;
    mcpContext?: McpWorkspaceContext;
  }): Promise<string> {
    const base = this.getSettings();
    const override = params.overrideSettings || {};
    const settings: AiSettings = {
      ...base,
      ...override,
      apiKey: override.apiKey?.trim() ? override.apiKey.trim() : base.apiKey,
    };

    switch (settings.provider) {
      case 'builtin':
        return this.sendViaBuiltin(
          params.prompt,
          params.systemPrompt,
          settings.model,
          params.token,
          params.mcpContext
        );

      case 'openai':
        return this.sendViaOpenAi(
          params.prompt,
          params.systemPrompt,
          settings.endpoint,
          settings.model,
          settings.apiKey,
          params.mcpContext
        );

      default:
        throw new Error(`Unsupported AI provider: ${settings.provider}`);
    }
  }

  private composeFullPrompt(prompt: string, systemPrompt?: string): string {
    if (!systemPrompt) {
      return prompt;
    }
    return `[System Instructions]\n${systemPrompt}\n[End System Instructions]\n\n${prompt}`;
  }

  /**
   * Executes a local AI CLI (`agy`, `claude`, `codex`) inside VS Code's built-in
   * Integrated Terminal (`vscode.window.createTerminal`).
   *
   * Why Integrated Terminal instead of hidden `cp.spawn`:
   * 1. VS Code's `ptyHost` attaches a real OS ConPTY, so Go/Rust child processes
   *    (such as `agy server`) NEVER pop up external `cmd.exe`/`conhost.exe` windows on Windows.
   * 2. Full transparency & user control: live tokens stream directly in the built-in
   *    `CodeExplorer AI` terminal tab, and the user can press `Ctrl+C` or kill the tab anytime.
   */
  private async runCliInIntegratedTerminal(params: {
    label: string;
    command: string;
    args: string[];
    stdinText?: string;
    timeoutMs?: number;
    token?: vscodeTypes.CancellationToken;
    mcpBanner?: string;
    prepareJobDir?: (jobDir: string) => { extraArgs?: string[]; workingDirectory?: string };
  }): Promise<{ code: number | null; stdout: string; stderr: string }> {
    let vscode: typeof vscodeTypes | null = null;
    try {
      vscode = getVsCode();
    } catch {
      vscode = null;
    }

    const jobDir = fs.mkdtempSync(path.join(os.tmpdir(), 'ce-ai-term-'));
    const prep = params.prepareJobDir ? params.prepareJobDir(jobDir) : {};
    const effectiveArgs = [...params.args, ...(prep.extraArgs || [])];
    const effectiveCwd = prep.workingDirectory || jobDir;

    // Fallback to direct spawn only in headless Node unit tests where `vscode.window.createTerminal` is absent
    if (!vscode?.window || typeof vscode.window.createTerminal !== 'function') {
      try {
        return await spawnProcessCollect({
          ...params,
          args: effectiveArgs,
        });
      } finally {
        try {
          fs.rmSync(jobDir, { recursive: true, force: true });
        } catch {}
      }
    }

    const { label, command, stdinText = '', timeoutMs = 240_000, token, mcpBanner } = params;
    const promptFile = path.join(jobDir, 'prompt.in');
    const argsFile = path.join(jobDir, 'args.json');
    const outFile = path.join(jobDir, 'raw.out');
    const errFile = path.join(jobDir, 'err.out');
    const codeTmpFile = path.join(jobDir, 'exit.code.tmp');
    const codeFile = path.join(jobDir, 'exit.code');

    fs.writeFileSync(promptFile, stdinText, { encoding: 'utf8' });
    fs.writeFileSync(argsFile, JSON.stringify(effectiveArgs), { encoding: 'utf8' });

    const isWin = process.platform === 'win32';
    let shellPath: string;
    let shellArgs: string[];

    if (isWin) {
      const scriptFile = path.join(jobDir, 'run.ps1');
      // Pure ASCII PowerShell script so both Windows PowerShell 5.1 (no-BOM default encoding)
      // and pwsh 7 parse it identically while streaming full UTF-8 output cleanly.
      const psScript = [
        'param(',
        '  [string]$Label,',
        '  [string]$McpBanner,',
        '  [string]$WorkDir,',
        '  [string]$CliPath,',
        '  [string]$ArgsJsonFile,',
        '  [string]$PromptFile,',
        '  [string]$OutFile,',
        '  [string]$ErrFile,',
        '  [string]$CodeTmpFile,',
        '  [string]$CodeFile',
        ')',
        "$ErrorActionPreference = 'Stop'",
        "$env:AGY_CLI_DISABLE_AUTO_UPDATE = 'true'",
        "$env:DISABLE_AUTOUPDATER = '1'",
        '$utf8NoBom = New-Object System.Text.UTF8Encoding($false)',
        '[Console]::InputEncoding  = $utf8NoBom',
        '[Console]::OutputEncoding = $utf8NoBom',
        '$cliArgs = Get-Content -LiteralPath $ArgsJsonFile -Raw -Encoding UTF8 | ConvertFrom-Json',
        'Write-Host "> CodeExplorer AI - VS Code Integrated Terminal" -ForegroundColor Cyan',
        'Write-Host "> Model:   $Label" -ForegroundColor Gray',
        'if ($McpBanner) { Write-Host "> MCP:     $McpBanner" -ForegroundColor Green }',
        'Write-Host "> Control: Press Ctrl+C or close terminal tab at any time to cancel" -ForegroundColor DarkGray',
        'Write-Host "--------------------------------------------------------------------" -ForegroundColor DarkGray',
        '$psi = New-Object System.Diagnostics.ProcessStartInfo',
        '$psi.FileName = $CliPath',
        'foreach ($a in $cliArgs) {',
        '  $s = [string]$a',
        '  $escaped = \'"\' + ($s -replace \'(\\\\*)"\', \'$1$1\\"\' -replace \'(\\\\+)$\', \'$1$1\') + \'"\'',
        '  $psi.Arguments = if ($psi.Arguments) { "$($psi.Arguments) $escaped" } else { $escaped }',
        '}',
        '$psi.WorkingDirectory = $WorkDir',
        '$psi.UseShellExecute = $false',
        '$psi.CreateNoWindow = $true',
        '$psi.RedirectStandardInput  = $true',
        '$psi.RedirectStandardOutput = $true',
        '$psi.RedirectStandardError  = $true',
        '$psi.StandardOutputEncoding = $utf8NoBom',
        '$psi.StandardErrorEncoding  = $utf8NoBom',
        '$proc = New-Object System.Diagnostics.Process',
        '$proc.StartInfo = $psi',
        '$outWriter = New-Object System.IO.StreamWriter($OutFile, $false, $utf8NoBom)',
        'try {',
        '  [void]$proc.Start()',
        '  $errTask = $proc.StandardError.ReadToEndAsync()',
        '  $promptBytes = [System.IO.File]::ReadAllBytes($PromptFile)',
        '  if ($promptBytes.Length -gt 0) {',
        '    $proc.StandardInput.BaseStream.Write($promptBytes, 0, $promptBytes.Length)',
        '  }',
        '  $proc.StandardInput.Close()',
        '  while ($null -ne ($line = $proc.StandardOutput.ReadLine())) {',
        '    $outWriter.WriteLine($line)',
        '    $outWriter.Flush()',
        '    try {',
        '      $ev = $line | ConvertFrom-Json -ErrorAction Stop',
        '      if ($ev.event -eq \'step_update\' -and $ev.step_update.step_type -eq \'tool\') {',
        '        if ($ev.step_update.state -eq \'ACTIVE\') {',
        '          Write-Host "`n[MCP] -> $($ev.step_update.tool_name)" -ForegroundColor Yellow',
        '        } elseif ($ev.step_update.state -eq \'DONE\') {',
        '          $dur = if ($null -ne $ev.step_update.duration_seconds) { " ($([Math]::Round([double]$ev.step_update.duration_seconds, 2))s)" } else { "" }',
        '          Write-Host "[MCP] <- $($ev.step_update.tool_name) done$dur" -ForegroundColor DarkGreen',
        '        }',
        '      } elseif ($ev.event -eq \'step_update\' -and $ev.step_update.text_delta) {',
        '        [Console]::Write([string]$ev.step_update.text_delta)',
        '      } elseif ($ev.event -eq \'result\' -and $ev.result.status -ne \'SUCCESS\' -and $ev.result.error) {',
        '        Write-Host "`n[Error] $($ev.result.error)" -ForegroundColor Red',
        '      }',
        '    } catch {',
        '      [Console]::WriteLine($line)',
        '    }',
        '  }',
        '  $proc.WaitForExit()',
        '  $outWriter.Flush()',
        '  $outWriter.Close()',
        '  $stderrText = $errTask.GetAwaiter().GetResult()',
        '  if ($stderrText) {',
        '    [System.IO.File]::WriteAllText($ErrFile, $stderrText, $utf8NoBom)',
        '    [Console]::Error.WriteLine($stderrText)',
        '  }',
        '  $exitCode = $proc.ExitCode',
        '  [System.IO.File]::WriteAllText($CodeTmpFile, "$exitCode", $utf8NoBom)',
        '  [System.IO.File]::Move($CodeTmpFile, $CodeFile)',
        '  if ($exitCode -eq 0) {',
        '    Write-Host "`n--------------------------------------------------------------------" -ForegroundColor DarkGray',
        '    Write-Host "[OK] Completed - loading domains into CodeExplorer..." -ForegroundColor Green',
        '  } else {',
        '    Write-Host "`n[ERR] CLI exited with code $exitCode" -ForegroundColor Red',
        '  }',
        '  exit $exitCode',
        '} finally {',
        '  try { $outWriter.Dispose() } catch {}',
        '  if (-not $proc.HasExited) { try { $proc.Kill() } catch {} }',
        '  $proc.Dispose()',
        '}',
      ].join('\r\n');
      fs.writeFileSync(scriptFile, psScript, { encoding: 'ascii' });

      const pwshFromPath = findInPath('pwsh')[0];
      const sysPs = path.join(
        process.env.SystemRoot || 'C:\\Windows',
        'System32',
        'WindowsPowerShell',
        'v1.0',
        'powershell.exe'
      );
      shellPath = pwshFromPath && fs.existsSync(pwshFromPath) ? pwshFromPath : sysPs;
      shellArgs = [
        '-NoLogo',
        '-NoProfile',
        '-ExecutionPolicy',
        'Bypass',
        '-File',
        scriptFile,
        '-Label',
        label,
        '-McpBanner',
        mcpBanner || '',
        '-WorkDir',
        effectiveCwd,
        '-CliPath',
        command,
        '-ArgsJsonFile',
        argsFile,
        '-PromptFile',
        promptFile,
        '-OutFile',
        outFile,
        '-ErrFile',
        errFile,
        '-CodeTmpFile',
        codeTmpFile,
        '-CodeFile',
        codeFile,
      ];
    } else {
      const scriptFile = path.join(jobDir, 'run.sh');
      const shQuote = (s: string) => `'${s.replace(/'/g, `'\\''`)}'`;
      const cmdLine = [command, ...effectiveArgs].map(shQuote).join(' ');
      const shScript = [
        '#!/bin/sh',
        'export AGY_CLI_DISABLE_AUTO_UPDATE=true',
        'export DISABLE_AUTOUPDATER=1',
        `cd ${shQuote(effectiveCwd)} || exit 1`,
        `printf '%s\\n' "> CodeExplorer AI - VS Code Integrated Terminal"`,
        `printf '%s\\n' ${shQuote(`> Model:   ${label}`)}`,
        ...(mcpBanner ? [`printf '%s\\n' ${shQuote(`> MCP:     ${mcpBanner}`)}`] : []),
        `printf '%s\\n' "> Control: Press Ctrl+C or close tab to cancel"`,
        `printf '%s\\n' "--------------------------------------------------------------------"`,
        `${cmdLine} < ${shQuote(promptFile)} 2> ${shQuote(errFile)} | tee ${shQuote(outFile)}`,
        'CODE=$?',
        `if [ -s ${shQuote(errFile)} ]; then cat ${shQuote(errFile)} >&2; fi`,
        `printf '%s' "$CODE" > ${shQuote(codeTmpFile)}`,
        `mv ${shQuote(codeTmpFile)} ${shQuote(codeFile)}`,
        'exit "$CODE"',
      ].join('\n');
      fs.writeFileSync(scriptFile, shScript, { encoding: 'utf8', mode: 0o700 });
      shellPath = '/bin/sh';
      shellArgs = [scriptFile];
    }

    // Dispose any previous completed CodeExplorer AI terminal tab so tabs don't accumulate
    if (this.activeCliTerminal && this.activeCliTerminal.exitStatus !== undefined) {
      try {
        this.activeCliTerminal.dispose();
      } catch {}
      this.activeCliTerminal = null;
    }

    const terminal = vscode.window.createTerminal({
      name: 'CodeExplorer AI',
      shellPath,
      shellArgs,
      cwd: effectiveCwd,
      env: {
        AGY_CLI_DISABLE_AUTO_UPDATE: 'true',
        DISABLE_AUTOUPDATER: '1',
      },
    });
    this.activeCliTerminal = terminal;
    // Show built-in VS Code Terminal panel at the bottom while keeping focus on Domain Studio
    terminal.show(true);

    return new Promise((resolve, reject) => {
      let settled = false;

      const cleanupJobDir = () => {
        try {
          fs.rmSync(jobDir, { recursive: true, force: true });
        } catch {}
      };

      const readOutputs = () => {
        const stdout = fs.existsSync(outFile) ? fs.readFileSync(outFile, 'utf8') : '';
        const stderr = fs.existsSync(errFile) ? fs.readFileSync(errFile, 'utf8') : '';
        const rawCode = fs.existsSync(codeFile) ? fs.readFileSync(codeFile, 'utf8').trim() : '';
        const parsedCode = rawCode !== '' && !Number.isNaN(Number(rawCode)) ? Number(rawCode) : null;
        return { code: parsedCode, stdout, stderr };
      };

      const finish = (fn: () => void) => {
        if (settled) return;
        settled = true;
        clearInterval(poller);
        clearTimeout(timer);
        closeDisp?.dispose();
        cancelDisp?.dispose();
        try {
          fn();
        } finally {
          cleanupJobDir();
        }
      };

      const poller = setInterval(() => {
        if (fs.existsSync(codeFile)) {
          const outputs = readOutputs();
          finish(() => resolve(outputs));
        }
      }, 200);

      const closeDisp = vscode!.window.onDidCloseTerminal((closedTerm) => {
        if (closedTerm !== terminal) return;
        if (this.activeCliTerminal === terminal) {
          this.activeCliTerminal = null;
        }
        if (fs.existsSync(codeFile)) {
          const outputs = readOutputs();
          finish(() => resolve(outputs));
        } else {
          finish(() => reject(new Error('Cancelled by user in VS Code terminal.')));
        }
      });

      const cancelDisp = token?.onCancellationRequested(() => {
        finish(() => {
          try {
            terminal.dispose();
          } catch {}
          if (this.activeCliTerminal === terminal) {
            this.activeCliTerminal = null;
          }
          reject(new Error('Cancelled by user.'));
        });
      });

      const timer = setTimeout(() => {
        finish(() => {
          try {
            terminal.dispose();
          } catch {}
          if (this.activeCliTerminal === terminal) {
            this.activeCliTerminal = null;
          }
          reject(new Error(`AI CLI timed out after ${Math.round(timeoutMs / 1000)}s.`));
        });
      }, timeoutMs);
    });
  }

  private async sendViaAgyCli(
    prompt: string,
    systemPrompt: string | undefined,
    agyModelId: string,
    token?: vscodeTypes.CancellationToken,
    mcpContext?: McpWorkspaceContext
  ): Promise<string> {
    const agyBin = resolveAgyCliBinary();
    if (!agyBin) {
      throw new Error('Antigravity CLI (agy) binary not found.');
    }
    const fullPrompt = this.composeFullPrompt(prompt, systemPrompt);
    const args = [
      '--no-server',
      '--disable-slash-commands',
      '--input-format',
      'stream-json',
      '--output-format',
      'stream-json',
    ];
    if (agyModelId && agyModelId !== 'default') {
      args.push('--model', agyModelId);
    }
    const ndjsonStdin = `${JSON.stringify({ event: 'user', message: { content: fullPrompt } })}\n`;
    const ceBin = mcpContext?.workspaceRoot ? resolveCodeExplorerCliBinary(mcpContext) : null;
    const enabledTools = [...(mcpContext?.enabledTools || DOMAIN_MCP_ENABLED_TOOLS)];

    const res = await this.runCliInIntegratedTerminal({
      label: `Antigravity (${agyModelId || 'default'})`,
      command: agyBin,
      args,
      stdinText: ndjsonStdin,
      timeoutMs: 240_000,
      token,
      mcpBanner: ceBin && mcpContext ? `${DOMAIN_MCP_SERVER_NAME} -> ce mcp --workspace ${mcpContext.workspaceRoot}` : undefined,
      prepareJobDir:
        ceBin && mcpContext
          ? (jobDir) => {
              const agentsDir = path.join(jobDir, '.agents');
              fs.mkdirSync(agentsDir, { recursive: true });
              const eagerTools: Record<string, { eager: boolean }> = {};
              for (const t of enabledTools) {
                eagerTools[t] = { eager: true };
              }
              fs.writeFileSync(
                path.join(agentsDir, 'mcp_config.json'),
                JSON.stringify(
                  {
                    mcpServers: {
                      [DOMAIN_MCP_SERVER_NAME]: {
                        command: ceBin,
                        args: ['mcp', '-q', '--workspace', mcpContext.workspaceRoot],
                        enabledTools,
                        tools: eagerTools,
                      },
                    },
                  },
                  null,
                  2
                ),
                'utf8'
              );
              const settingsFile = path.join(jobDir, 'agy-settings.json');
              fs.writeFileSync(
                settingsFile,
                JSON.stringify(
                  {
                    trustedWorkspaces: [jobDir],
                    permissions: {
                      allow: [`mcp(${DOMAIN_MCP_SERVER_NAME}/*)`],
                    },
                  },
                  null,
                  2
                ),
                'utf8'
              );
              return {
                extraArgs: ['--settings', settingsFile],
                workingDirectory: jobDir,
              };
            }
          : undefined,
    });
    const parsed = parseAgyStreamJsonOutput(res.stdout);
    if (parsed.error) {
      throw new Error(`Antigravity CLI (agy): ${parsed.error}`);
    }
    if (res.code !== 0 && !parsed.response) {
      const detail = (res.stderr || res.stdout || '').trim();
      throw new Error(`Antigravity CLI (agy) failed (exit ${res.code}): ${detail || 'Unknown error'}`);
    }
    return parsed.response;
  }

  private async sendViaClaudeCli(
    prompt: string,
    systemPrompt: string | undefined,
    modelAlias: string,
    token?: vscodeTypes.CancellationToken,
    mcpContext?: McpWorkspaceContext
  ): Promise<string> {
    const claudeBin = resolveClaudeCliBinary();
    if (!claudeBin) {
      throw new Error('Claude Code CLI (claude) not found.');
    }
    const fullPrompt = this.composeFullPrompt(prompt, systemPrompt);
    const ceBin = mcpContext?.workspaceRoot ? resolveCodeExplorerCliBinary(mcpContext) : null;
    const args = ['-p', '--no-session-persistence', '--output-format', 'text'];
    if (!ceBin) {
      args.push('--safe-mode', '--tools', '');
    }
    const [baseClaudeAlias, claudeEffort] = (modelAlias || 'default').split('@');
    if (baseClaudeAlias && baseClaudeAlias !== 'default') {
      args.push('--model', baseClaudeAlias);
    }
    if (claudeEffort) {
      args.push('--effort', claudeEffort);
    }

    const res = await this.runCliInIntegratedTerminal({
      label: `Claude Code CLI (${modelAlias || 'default'})`,
      command: claudeBin,
      args,
      stdinText: fullPrompt,
      timeoutMs: 240_000,
      token,
      mcpBanner: ceBin && mcpContext ? `${DOMAIN_MCP_SERVER_NAME} -> ce mcp --workspace ${mcpContext.workspaceRoot}` : undefined,
      prepareJobDir:
        ceBin && mcpContext
          ? (jobDir) => {
              const mcpFile = path.join(jobDir, 'claude-mcp.json');
              fs.writeFileSync(
                mcpFile,
                JSON.stringify(
                  {
                    mcpServers: {
                      [DOMAIN_MCP_SERVER_NAME]: {
                        command: ceBin,
                        args: ['mcp', '-q', '--workspace', mcpContext.workspaceRoot],
                      },
                    },
                  },
                  null,
                  2
                ),
                'utf8'
              );
              const allowedTools = (mcpContext.enabledTools || DOMAIN_MCP_ENABLED_TOOLS).map(
                (t) => `mcp__${DOMAIN_MCP_SERVER_NAME}__${t}`
              );
              return {
                extraArgs: [
                  '--mcp-config',
                  mcpFile,
                  '--strict-mcp-config',
                  '--allowedTools',
                  allowedTools.join(','),
                  '--disallowedTools',
                  'Bash,Edit,Write,NotebookEdit',
                ],
                workingDirectory: jobDir,
              };
            }
          : undefined,
    });
    if (res.code !== 0) {
      const detail = (res.stdout || res.stderr || '').trim();
      throw new Error(`Claude Code CLI failed (exit ${res.code}): ${detail || 'Run "claude auth login" in terminal.'}`);
    }
    return res.stdout.trim();
  }

  private async sendViaCodexCli(
    prompt: string,
    systemPrompt: string | undefined,
    modelAlias: string,
    token?: vscodeTypes.CancellationToken,
    mcpContext?: McpWorkspaceContext
  ): Promise<string> {
    const codexBin = resolveCodexCliBinary();
    if (!codexBin) {
      throw new Error('OpenAI Codex CLI (codex) not found.');
    }
    const fullPrompt = this.composeFullPrompt(prompt, systemPrompt);
    const outFile = path.join(
      os.tmpdir(),
      `ce-codex-out-${process.pid}-${Date.now()}-${Math.random().toString(36).slice(2)}.txt`
    );
    const ceBin = mcpContext?.workspaceRoot ? resolveCodeExplorerCliBinary(mcpContext) : null;
    const args = [
      'exec',
      '-s',
      'read-only',
      '--ephemeral',
      '--skip-git-repo-check',
      '--ignore-user-config',
      '--color',
      'never',
      '-o',
      outFile,
    ];
    if (ceBin && mcpContext) {
      args.push(
        '-c',
        `mcp_servers.${DOMAIN_MCP_SERVER_NAME}.command=${JSON.stringify(ceBin)}`,
        '-c',
        `mcp_servers.${DOMAIN_MCP_SERVER_NAME}.args=${JSON.stringify(['mcp', '-q', '--workspace', mcpContext.workspaceRoot])}`
      );
    }
    const [baseCodexModel, codexEffort] = (modelAlias || 'default').split('@');
    if (baseCodexModel && baseCodexModel !== 'default') {
      args.push('-m', baseCodexModel);
    }
    if (codexEffort) {
      args.push('-c', `model_reasoning_effort=${JSON.stringify(codexEffort)}`);
    }
    args.push('-');

    try {
      const res = await this.runCliInIntegratedTerminal({
        label: `OpenAI Codex CLI (${modelAlias || 'default'})`,
        command: codexBin,
        args,
        stdinText: fullPrompt,
        timeoutMs: 240_000,
        token,
        mcpBanner: ceBin && mcpContext ? `${DOMAIN_MCP_SERVER_NAME} -> ce mcp --workspace ${mcpContext.workspaceRoot}` : undefined,
      });
      if (res.code !== 0) {
        const detail = (res.stderr || res.stdout || '').trim().split(/\r?\n/).slice(-4).join(' ');
        throw new Error(`Codex CLI failed (exit ${res.code}): ${detail}`);
      }
      if (fs.existsSync(outFile)) {
        return fs.readFileSync(outFile, 'utf8').trim();
      }
      return res.stdout.trim();
    } finally {
      try {
        if (fs.existsSync(outFile)) fs.unlinkSync(outFile);
      } catch {}
    }
  }

  private async sendViaBuiltin(
    prompt: string,
    systemPrompt?: string,
    preferredModelId?: string,
    token?: vscodeTypes.CancellationToken,
    mcpContext?: McpWorkspaceContext
  ): Promise<string> {
    // 1. Explicit CLI-backed built-in model prefix (`agy:*`, `claude:*`, `codex:*`)
    if (preferredModelId?.startsWith('agy:')) {
      return this.sendViaAgyCli(
        prompt,
        systemPrompt,
        preferredModelId.slice('agy:'.length),
        token,
        mcpContext
      );
    }
    if (preferredModelId?.startsWith('claude:')) {
      return this.sendViaClaudeCli(
        prompt,
        systemPrompt,
        preferredModelId.slice('claude:'.length),
        token,
        mcpContext
      );
    }
    if (preferredModelId?.startsWith('codex:')) {
      return this.sendViaCodexCli(
        prompt,
        systemPrompt,
        preferredModelId.slice('codex:'.length),
        token,
        mcpContext
      );
    }

    // 2. Native VS Code `vscode.lm` API (GitHub Copilot Chat, etc.)
    const vscode = getVsCode();
    const lm = (vscode as any).lm;
    let models: any[] = [];
    if (lm && typeof lm.selectChatModels === 'function') {
      try {
        if (preferredModelId) {
          models = await lm.selectChatModels({ id: preferredModelId });
        }
        if (!models || models.length === 0) {
          models = await lm.selectChatModels();
        }
      } catch {
        models = [];
      }
    }

    if (models && models.length > 0) {
      const selectedModel = models[0];
      const messages: any[] = [];
      const chatMsg = (vscode as any).LanguageModelChatMessage;
      const ToolResultPart = (vscode as any).LanguageModelToolResultPart;
      const TextPart = (vscode as any).LanguageModelTextPart;

      if (systemPrompt && chatMsg?.User) {
        messages.push(chatMsg.User(`[System Instructions]\n${systemPrompt}\n\n[End System Instructions]`));
      }
      if (chatMsg?.User) {
        messages.push(chatMsg.User(prompt));
      } else {
        messages.push({ role: 1, content: prompt });
      }

      const ceBin = mcpContext?.workspaceRoot ? resolveCodeExplorerCliBinary(mcpContext) : null;
      if (ceBin && mcpContext) {
        const mcpClient = new CodeExplorerMcpClient(ceBin, mcpContext.workspaceRoot);
        try {
          await mcpClient.initialize();
          const mcpTools = await mcpClient.listTools(
            mcpContext.enabledTools || DOMAIN_MCP_ENABLED_TOOLS
          );
          const lmTools = mcpTools.map((t) => ({
            name: t.name,
            description: t.description || t.name,
            inputSchema: t.inputSchema || { type: 'object', properties: {} },
          }));

          for (let round = 0; round < 8; round++) {
            const response = await selectedModel.sendRequest(messages, { tools: lmTools }, token);
            let textOut = '';
            const toolCalls: any[] = [];

            if (response.stream) {
              for await (const part of response.stream) {
                if (part && typeof part.callId === 'string' && typeof part.name === 'string') {
                  toolCalls.push(part);
                } else if (part && typeof part.value === 'string') {
                  textOut += part.value;
                }
              }
            } else {
              for await (const chunk of response.text) {
                textOut += chunk;
              }
            }

            if (toolCalls.length === 0 || !chatMsg?.Assistant || !ToolResultPart || !TextPart) {
              return textOut;
            }

            messages.push(chatMsg.Assistant(toolCalls));
            const resultParts: any[] = [];
            for (const tc of toolCalls) {
              const toolOutput = await mcpClient.callTool(tc.name, tc.input || {});
              resultParts.push(new ToolResultPart(tc.callId, [new TextPart(toolOutput)]));
            }
            messages.push(chatMsg.User(resultParts));
          }
        } finally {
          mcpClient.dispose();
        }
      }

      const response = await selectedModel.sendRequest(messages, {}, token);
      let output = '';
      for await (const chunk of response.text) {
        output += chunk;
      }
      return output;
    }

    // 3. Automatic fallback when `vscode.lm` has 0 models (e.g. Antigravity IDE / VS Code + Antigravity)
    if (resolveAgyCliBinary()) {
      const agyModels = this.discoverAgyCliModels();
      const firstAgy = agyModels[0]?.id?.replace(/^agy:/, '') || 'default';
      return this.sendViaAgyCli(prompt, systemPrompt, firstAgy, token, mcpContext);
    }
    if (resolveClaudeCliBinary()) {
      return this.sendViaClaudeCli(prompt, systemPrompt, 'sonnet', token, mcpContext);
    }
    if (resolveCodexCliBinary()) {
      return this.sendViaCodexCli(prompt, systemPrompt, 'default', token, mcpContext);
    }

    throw new Error(
      'No built-in IDE models (vscode.lm) or local AI CLIs (agy, claude, codex) found. Configure an OpenAI-compatible endpoint in AI Settings.'
    );
  }

  private async sendViaOpenAi(
    prompt: string,
    systemPrompt: string | undefined,
    endpoint: string,
    modelName: string,
    apiKey?: string,
    mcpContext?: McpWorkspaceContext
  ): Promise<string> {
    const cleanEp = (endpoint || 'http://localhost:11434/v1').replace(/\/$/, '');
    const url = `${cleanEp}/chat/completions`;

    const messages: any[] = [];
    if (systemPrompt) {
      messages.push({ role: 'system', content: systemPrompt });
    }
    messages.push({ role: 'user', content: prompt });

    const headers: Record<string, string> = {
      'Content-Type': 'application/json',
    };
    if (apiKey) {
      headers.Authorization = `Bearer ${apiKey}`;
    }

    const ceBin = mcpContext?.workspaceRoot ? resolveCodeExplorerCliBinary(mcpContext) : null;
    if (ceBin && mcpContext) {
      const mcpClient = new CodeExplorerMcpClient(ceBin, mcpContext.workspaceRoot);
      try {
        await mcpClient.initialize();
        const mcpTools = await mcpClient.listTools(
          mcpContext.enabledTools || DOMAIN_MCP_ENABLED_TOOLS
        );
        const openAiTools = mcpTools.map((t) => ({
          type: 'function',
          function: {
            name: t.name,
            description: t.description || t.name,
            parameters: t.inputSchema || { type: 'object', properties: {} },
          },
        }));

        for (let round = 0; round < 8; round++) {
          const res = await fetch(url, {
            method: 'POST',
            headers,
            body: JSON.stringify({
              model: modelName || 'default',
              messages,
              tools: openAiTools,
              temperature: 0.1,
            }),
          });

          if (!res.ok) {
            // If a local endpoint doesn't support OpenAI tool-calling, fall back to pre-fetching architecture_map via MCP
            if (round === 0 && res.status === 400) {
              const archMap = await mcpClient.callTool('get_architecture_map', {});
              const clusters = await mcpClient.callTool('get_workspace_clusters', {}).catch(() => '');
              messages.push({
                role: 'user',
                content: `CodeExplorer MCP get_architecture_map output:\n${archMap}\n\nget_workspace_clusters:\n${clusters}`,
              });
              break;
            }
            const errText = await res.text();
            throw new Error(`OpenAI request failed (${res.status}): ${errText}`);
          }

          const data = (await res.json()) as any;
          const msg = data.choices?.[0]?.message;
          if (!msg) return '';

          const toolCalls = Array.isArray(msg.tool_calls) ? msg.tool_calls : [];
          if (toolCalls.length === 0) {
            return msg.content ?? '';
          }

          messages.push(msg);
          for (const tc of toolCalls) {
            const fnName = tc.function?.name;
            let parsedArgs: Record<string, unknown> = {};
            try {
              parsedArgs = tc.function?.arguments ? JSON.parse(tc.function.arguments) : {};
            } catch {}
            const toolOutput = await mcpClient
              .callTool(fnName, parsedArgs)
              .catch((e: Error) => `Error: ${e.message}`);
            messages.push({
              role: 'tool',
              tool_call_id: tc.id,
              content: toolOutput,
            });
          }
        }
      } finally {
        mcpClient.dispose();
      }
    }

    const res = await fetch(url, {
      method: 'POST',
      headers,
      body: JSON.stringify({
        model: modelName || 'default',
        messages,
        temperature: 0.1,
      }),
    });

    if (!res.ok) {
      const errText = await res.text();
      throw new Error(`OpenAI request failed (${res.status}): ${errText}`);
    }

    const data = (await res.json()) as any;
    return data.choices?.[0]?.message?.content ?? '';
  }

  /**
   * Tests the connection with the given settings.
   */
  public async testConnection(settings: AiSettings): Promise<{ success: boolean; message: string }> {
    try {
      if (settings.provider === 'builtin') {
        const res = await this.sendPrompt({
          prompt: 'Do not use any tools. Respond strictly with valid JSON: {"status": "ok"}',
          overrideSettings: settings,
        });
        return { success: true, message: `Connected! Response: ${res.slice(0, 80).trim()}` };
      }

      if (settings.provider === 'openai') {
        const res = await this.sendPrompt({
          prompt: 'Respond with valid JSON: {"status": "ok"}',
          overrideSettings: settings,
        });
        return { success: true, message: `Connected to ${settings.endpoint}! Response: ${res.slice(0, 80).trim()}` };
      }

      return { success: false, message: `Unknown provider: ${settings.provider}` };
    } catch (err: any) {
      return { success: false, message: err.message || String(err) };
    }
  }
}
