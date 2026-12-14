import type * as vscodeTypes from 'vscode';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import type { ProcessManager } from './processManager';
import { findInPath } from './binaryManager';

export const MCP_PROVIDER_ID = 'codeExplorer.mcpProvider';
export const MCP_SERVER_KEY = 'codeexplorer';
export const MCP_SERVER_LABEL = 'CodeExplorer';
export const CMD_REGISTER_MCP = 'codeExplorer.registerMcp';
export const STATE_MCP_CONSENT = 'codeExplorer.mcpRegistrationConsent';
const CONFIG_NAMESPACE = 'codeExplorer';
const SETTING_MCP_PROMPT_TO_REGISTER = 'mcp.promptToRegister';

const SECTION_MCP_SERVERS = 'mcpServers';
const SECTION_VSCODE_SERVERS = 'servers';
const ARG_MCP = 'mcp';
const ARG_QUIET = '-q';
const ENV_WORKSPACE_ROOT = 'WORKSPACE_ROOT';
const VSCODE_MODULE_ID = 'vscode';
const UTF8_ENCODING = 'utf8';
const NATIVE_VSCODE_ID = 'vscode-native';
const NATIVE_VSCODE_DISPLAY_NAME = 'VS Code (Native MCP)';
const NATIVE_VSCODE_DETAIL = 'Built-in VS Code MCP provider API (GitHub Copilot Agent Mode)';
const ACTION_REGISTER_MCP = 'Register MCP';
const ACTION_LATER = 'Later';
const ACTION_DONT_ASK_AGAIN = "Don't Ask Again";
const CONSENT_APPROVED = 'approved';
const CONSENT_DISMISSED = 'dismissed';
const PROMPT_REGISTER_MCP =
  'CodeExplorer: Register the MCP server so AI coding agents can query the architecture graph?';
const QUICK_PICK_PLACEHOLDER =
  'Select AI coding agents / IDEs where CodeExplorer MCP should be registered';
const JSON_INDENT = 2;

export type McpConsentState = 'approved' | 'dismissed' | undefined;

export type HostIdeKind =
  | 'cursor'
  | 'antigravity'
  | 'windsurf'
  | 'kiro'
  | 'trae'
  | 'vscodium'
  | 'vscode-insiders'
  | 'vscode'
  | 'unknown';

export interface McpPathContext {
  homeDir: string;
  platform: NodeJS.Platform;
  appDataDir?: string;
  xdgConfigHome?: string;
  workspaceRoot?: string;
}

export interface McpConfigCheckPath {
  filePath: string;
  sectionKey: string;
}

export interface McpEnvironmentSpec {
  id: string;
  hostKind?: Exclude<HostIdeKind, 'unknown'>;
  displayName: string;
  matchTokens?: readonly string[];
  sectionKey: string;
  format: 'standard' | 'vscode';
  prefersNativeProvider?: boolean;
  isCompanionAgent?: boolean;
  resolveWritePath: (ctx: McpPathContext) => string;
  resolveCheckPaths: (ctx: McpPathContext) => McpConfigCheckPath[];
  resolveInstallHintDir?: (ctx: McpPathContext) => string;
}

export type McpMergeStatus =
  | 'added'
  | 'updated'
  | 'healed'
  | 'unchanged'
  | 'skipped-missing'
  | 'skipped-invalid-json'
  | 'error';

export interface McpExecutableSpec {
  command: string;
  args: string[];
}

export interface McpConfigTarget {
  id: string;
  displayName: string;
  filePath: string;
  sectionKey: string;
  format: 'standard' | 'vscode';
  createIfMissing: boolean;
}

export interface McpMergeOutcome {
  target: McpConfigTarget;
  status: McpMergeStatus;
  details?: string;
}

function getVsCode(): typeof vscodeTypes | undefined {
  try {
    return require(VSCODE_MODULE_ID);
  } catch (err) {
    return err ? undefined : undefined;
  }
}

function getIdeUserMcpPath(
  appFolder: string,
  platform: NodeJS.Platform = process.platform,
  homeDir: string = os.homedir(),
  appDataDir: string | undefined = process.env.APPDATA,
  xdgConfigHome: string | undefined = process.env.XDG_CONFIG_HOME
): string {
  if (platform === 'win32') {
    const base = appDataDir || path.join(homeDir, 'AppData', 'Roaming');
    return path.join(base, appFolder, 'User', 'mcp.json');
  }
  if (platform === 'darwin') {
    return path.join(homeDir, 'Library', 'Application Support', appFolder, 'User', 'mcp.json');
  }
  const configBase = xdgConfigHome && xdgConfigHome.trim().length > 0
    ? xdgConfigHome.trim()
    : path.join(homeDir, '.config');
  return path.join(configBase, appFolder, 'User', 'mcp.json');
}

export function getVsCodeUserMcpPath(
  isInsiders = false,
  platform: NodeJS.Platform = process.platform,
  homeDir: string = os.homedir(),
  appDataDir: string | undefined = process.env.APPDATA,
  xdgConfigHome: string | undefined = process.env.XDG_CONFIG_HOME
): string {
  const codeDir = isInsiders ? 'Code - Insiders' : 'Code';
  return getIdeUserMcpPath(codeDir, platform, homeDir, appDataDir, xdgConfigHome);
}

function resolveAntigravityConfigPath(homeDir: string): string {
  const agyDir = path.join(homeDir, '.gemini', 'antigravity');
  if (fs.existsSync(agyDir)) {
    return path.join(agyDir, 'mcp_config.json');
  }
  const geminiConfigDir = path.join(homeDir, '.gemini', 'config');
  if (fs.existsSync(geminiConfigDir)) {
    return path.join(geminiConfigDir, 'mcp_config.json');
  }
  return path.join(agyDir, 'mcp_config.json');
}

function userMcpPath(appFolder: string, ctx: McpPathContext): string {
  return getIdeUserMcpPath(appFolder, ctx.platform, ctx.homeDir, ctx.appDataDir, ctx.xdgConfigHome);
}

interface McpEnvInput {
  id: string;
  hostKind?: Exclude<HostIdeKind, 'unknown'>;
  displayName: string;
  matchTokens?: readonly string[];
  format?: 'standard' | 'vscode';
  prefersNativeProvider?: boolean;
  isCompanionAgent?: boolean;
  resolveWritePath: (ctx: McpPathContext) => string;
  extraUserChecks?: (ctx: McpPathContext) => McpConfigCheckPath[];
  workspaceChecks?: ReadonlyArray<{ rel: readonly string[]; sectionKey?: string }>;
  resolveInstallHintDir?: (ctx: McpPathContext) => string;
}

function defineMcpEnv(input: McpEnvInput): McpEnvironmentSpec {
  const format = input.format ?? 'standard';
  const sectionKey = format === 'vscode' ? SECTION_VSCODE_SERVERS : SECTION_MCP_SERVERS;
  return {
    id: input.id,
    hostKind: input.hostKind,
    displayName: input.displayName,
    matchTokens: input.matchTokens,
    sectionKey,
    format,
    prefersNativeProvider: input.prefersNativeProvider,
    isCompanionAgent: input.isCompanionAgent,
    resolveWritePath: input.resolveWritePath,
    resolveInstallHintDir: input.resolveInstallHintDir,
    resolveCheckPaths: (ctx) => {
      const checks: McpConfigCheckPath[] = [
        { filePath: input.resolveWritePath(ctx), sectionKey },
        ...(input.extraUserChecks?.(ctx) ?? []),
      ];
      if (ctx.workspaceRoot && input.workspaceChecks) {
        for (const wc of input.workspaceChecks) {
          checks.push({
            filePath: path.join(ctx.workspaceRoot, ...wc.rel),
            sectionKey: wc.sectionKey ?? sectionKey,
          });
        }
      }
      return checks;
    },
  };
}

const VSCODE_WS_CHECK = [{ rel: ['.vscode', 'mcp.json'] }] as const;

/**
 * Declarative registry of supported IDEs and AI coding agents, their detection tokens,
 * primary writable MCP config path, and all user/workspace paths to inspect.
 * Order matters for `detectHostIdeKind`: more specific forks precede generic `vscode`.
 */
export const MCP_ENVIRONMENTS: readonly McpEnvironmentSpec[] = [
  defineMcpEnv({
    id: 'cursor',
    hostKind: 'cursor',
    displayName: 'Cursor',
    matchTokens: ['cursor'],
    resolveWritePath: (ctx) => path.join(ctx.homeDir, '.cursor', 'mcp.json'),
    workspaceChecks: [{ rel: ['.cursor', 'mcp.json'] }],
    resolveInstallHintDir: (ctx) => path.join(ctx.homeDir, '.cursor'),
  }),
  defineMcpEnv({
    id: 'antigravity',
    hostKind: 'antigravity',
    displayName: 'Google Antigravity',
    matchTokens: ['antigravity'],
    resolveWritePath: (ctx) => resolveAntigravityConfigPath(ctx.homeDir),
    extraUserChecks: (ctx) => [
      { filePath: path.join(ctx.homeDir, '.gemini', 'antigravity', 'mcp_config.json'), sectionKey: SECTION_MCP_SERVERS },
      { filePath: path.join(ctx.homeDir, '.gemini', 'config', 'mcp_config.json'), sectionKey: SECTION_MCP_SERVERS },
      { filePath: userMcpPath('Antigravity', ctx), sectionKey: SECTION_VSCODE_SERVERS },
    ],
    workspaceChecks: [
      { rel: ['.agents', 'mcp_config.json'] },
      { rel: ['.vscode', 'mcp.json'], sectionKey: SECTION_VSCODE_SERVERS },
    ],
    resolveInstallHintDir: (ctx) => path.join(ctx.homeDir, '.gemini'),
  }),
  defineMcpEnv({
    id: 'windsurf',
    hostKind: 'windsurf',
    displayName: 'Windsurf',
    matchTokens: ['windsurf'],
    resolveWritePath: (ctx) => path.join(ctx.homeDir, '.codeium', 'windsurf', 'mcp_config.json'),
    workspaceChecks: [{ rel: ['.windsurf', 'mcp.json'] }],
    resolveInstallHintDir: (ctx) => path.join(ctx.homeDir, '.codeium', 'windsurf'),
  }),
  defineMcpEnv({
    id: 'kiro',
    hostKind: 'kiro',
    displayName: 'Kiro',
    matchTokens: ['kiro'],
    resolveWritePath: (ctx) => path.join(ctx.homeDir, '.kiro', 'settings', 'mcp.json'),
    workspaceChecks: [{ rel: ['.kiro', 'settings', 'mcp.json'] }],
    resolveInstallHintDir: (ctx) => path.join(ctx.homeDir, '.kiro'),
  }),
  defineMcpEnv({
    id: 'trae',
    hostKind: 'trae',
    displayName: 'Trae',
    matchTokens: ['trae'],
    resolveWritePath: (ctx) => userMcpPath('Trae', ctx),
    workspaceChecks: [{ rel: ['.trae', 'mcp.json'] }],
    resolveInstallHintDir: (ctx) => path.dirname(userMcpPath('Trae', ctx)),
  }),
  defineMcpEnv({
    id: 'vscodium',
    hostKind: 'vscodium',
    displayName: 'VSCodium',
    matchTokens: ['vscodium', 'codium'],
    format: 'vscode',
    prefersNativeProvider: true,
    resolveWritePath: (ctx) => userMcpPath('VSCodium', ctx),
    workspaceChecks: VSCODE_WS_CHECK,
    resolveInstallHintDir: (ctx) => path.dirname(userMcpPath('VSCodium', ctx)),
  }),
  defineMcpEnv({
    id: 'vscode-insiders',
    hostKind: 'vscode-insiders',
    displayName: 'VS Code User MCP',
    matchTokens: ['insiders'],
    format: 'vscode',
    prefersNativeProvider: true,
    resolveWritePath: (ctx) => userMcpPath('Code - Insiders', ctx),
    workspaceChecks: VSCODE_WS_CHECK,
  }),
  defineMcpEnv({
    id: 'vscode',
    hostKind: 'vscode',
    displayName: 'VS Code User MCP',
    matchTokens: ['visual studio code', 'vscode'],
    format: 'vscode',
    prefersNativeProvider: true,
    resolveWritePath: (ctx) => userMcpPath('Code', ctx),
    workspaceChecks: VSCODE_WS_CHECK,
  }),
  defineMcpEnv({
    id: 'claude-code',
    displayName: 'Claude Code',
    isCompanionAgent: true,
    resolveWritePath: (ctx) => path.join(ctx.homeDir, '.claude.json'),
  }),
  defineMcpEnv({
    id: 'gemini-cli',
    displayName: 'Gemini CLI',
    resolveWritePath: (ctx) => path.join(ctx.homeDir, '.gemini', 'settings.json'),
    resolveInstallHintDir: (ctx) => path.join(ctx.homeDir, '.gemini'),
  }),
];

export function detectHostIdeKind(appName = '', uriScheme = ''): HostIdeKind {
  const haystack = `${appName} ${uriScheme}`.toLowerCase();
  for (const env of MCP_ENVIRONMENTS) {
    if (env.hostKind && env.matchTokens?.some((tok) => haystack.includes(tok))) {
      return env.hostKind;
    }
  }
  return 'unknown';
}

export function getMcpEnvironmentSpec(hostKind: HostIdeKind): McpEnvironmentSpec | undefined {
  if (hostKind === 'unknown') return undefined;
  return MCP_ENVIRONMENTS.find((env) => env.hostKind === hostKind);
}

export function resolveMcpTargetPath(
  hostKind: HostIdeKind,
  options: Partial<McpPathContext> = {}
): string | undefined {
  const spec = getMcpEnvironmentSpec(hostKind);
  if (!spec) return undefined;
  const ctx: McpPathContext = {
    homeDir: options.homeDir || os.homedir(),
    platform: options.platform || process.platform,
    appDataDir: options.appDataDir ?? process.env.APPDATA,
    xdgConfigHome: options.xdgConfigHome ?? process.env.XDG_CONFIG_HOME,
    workspaceRoot: options.workspaceRoot,
  };
  return spec.resolveWritePath(ctx);
}

export function resolveMcpTargets(options: {
  hostKind: HostIdeKind;
  nativeProviderSupported: boolean;
  includeAllKnownTargets?: boolean;
  homeDir?: string;
  platform?: NodeJS.Platform;
  appDataDir?: string;
  xdgConfigHome?: string;
}): McpConfigTarget[] {
  const ctx: McpPathContext = {
    homeDir: options.homeDir || os.homedir(),
    platform: options.platform || process.platform,
    appDataDir: options.appDataDir ?? process.env.APPDATA,
    xdgConfigHome: options.xdgConfigHome ?? process.env.XDG_CONFIG_HOME,
  };
  const all = Boolean(options.includeAllKnownTargets);
  const targets: McpConfigTarget[] = [];

  for (const env of MCP_ENVIRONMENTS) {
    const isCurrentHost = env.hostKind !== undefined && env.hostKind === options.hostKind;

    if (env.isCompanionAgent) {
      targets.push({
        id: env.id,
        displayName: env.displayName,
        filePath: env.resolveWritePath(ctx),
        sectionKey: env.sectionKey,
        format: env.format,
        createIfMissing: false,
      });
      continue;
    }

    if (env.prefersNativeProvider) {
      if ((isCurrentHost && !options.nativeProviderSupported) || (all && isCurrentHost)) {
        targets.push({
          id: env.hostKind === 'vscode-insiders' ? 'vscode' : env.id,
          displayName: env.displayName,
          filePath: env.resolveWritePath(ctx),
          sectionKey: env.sectionKey,
          format: env.format,
          createIfMissing: true,
        });
      }
      continue;
    }

    if (isCurrentHost || all) {
      const hintDir = env.resolveInstallHintDir?.(ctx);
      targets.push({
        id: env.id,
        displayName: env.displayName,
        filePath: env.resolveWritePath(ctx),
        sectionKey: env.sectionKey,
        format: env.format,
        createIfMissing: isCurrentHost || (all && Boolean(hintDir && fs.existsSync(hintDir))),
      });
    }
  }

  return targets;
}

export function isCommandReachable(
  command: string | undefined,
  platform: NodeJS.Platform = process.platform,
  envPath: string | undefined = process.env.PATH
): boolean {
  if (!command || typeof command !== 'string') return false;
  const trimmed = command.trim();
  if (!trimmed) return false;

  if (path.isAbsolute(trimmed) || trimmed.includes('/') || trimmed.includes('\\')) {
    return fs.existsSync(trimmed);
  }

  return findInPath(trimmed, envPath, platform).length > 0;
}

export function buildMcpEntryPayload(
  executable: McpExecutableSpec,
  format: 'standard' | 'vscode'
): Record<string, unknown> {
  const args = [...executable.args, ARG_MCP, ARG_QUIET];
  if (format === 'vscode') {
    return {
      type: 'stdio',
      command: executable.command,
      args,
    };
  }
  return {
    command: executable.command,
    args,
  };
}

export function mergeMcpServerConfigFile(
  target: McpConfigTarget,
  executable: McpExecutableSpec,
  options: {
    force?: boolean;
    platform?: NodeJS.Platform;
    envPath?: string;
  } = {}
): McpMergeOutcome {
  const fileExists = fs.existsSync(target.filePath);
  if (!fileExists && !target.createIfMissing) {
    return { target, status: 'skipped-missing' };
  }

  let root: Record<string, any> = {};
  if (fileExists) {
    try {
      const raw = fs.readFileSync(target.filePath, UTF8_ENCODING);
      if (raw.trim().length > 0) {
        const parsed = JSON.parse(raw);
        if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
          return { target, status: 'skipped-invalid-json', details: 'Root JSON value is not an object.' };
        }
        root = parsed;
      }
    } catch (err: any) {
      return {
        target,
        status: 'skipped-invalid-json',
        details: err?.message || 'Failed to parse existing JSON config.',
      };
    }
  }

  const existingSection = root[target.sectionKey];
  const section: Record<string, any> =
    existingSection && typeof existingSection === 'object' && !Array.isArray(existingSection)
      ? existingSection
      : {};
  root[target.sectionKey] = section;

  const existingKey = findCodeExplorerEntryKey(section) ?? MCP_SERVER_KEY;
  const currentEntry = section[existingKey];
  const desiredEntry = buildMcpEntryPayload(executable, target.format);

  let status: McpMergeStatus = 'added';
  if (currentEntry && typeof currentEntry === 'object') {
    if (!options.force) {
      const hasUrl =
        (typeof currentEntry.url === 'string' && currentEntry.url.trim().length > 0) ||
        (typeof currentEntry.serverUrl === 'string' && currentEntry.serverUrl.trim().length > 0);
      if (hasUrl) {
        return { target, status: 'unchanged' };
      }
      const currentCmd = typeof currentEntry.command === 'string' ? currentEntry.command : undefined;
      const normCurrent = (currentCmd || '').replace(/\\/g, '/').toLowerCase();
      const normDesired = executable.command.replace(/\\/g, '/').toLowerCase();
      const isStaleManagedPath =
        normCurrent !== normDesired &&
        (normCurrent.includes('/.dotnet/tools/') ||
          normCurrent.includes('globalstorage/vmikhailov.code-explorer-vscode/') ||
          normCurrent.includes('vmikhailov.code-explorer-vscode-'));
      if (!isStaleManagedPath && isCommandReachable(currentCmd, options.platform, options.envPath)) {
        return { target, status: 'unchanged' };
      }
      status = 'healed';
    } else {
      const sameJson = JSON.stringify(currentEntry) === JSON.stringify(desiredEntry);
      if (sameJson) {
        return { target, status: 'unchanged' };
      }
      status = 'updated';
    }
  }

  section[existingKey] = desiredEntry;

  try {
    const dir = path.dirname(target.filePath);
    if (!fs.existsSync(dir)) {
      fs.mkdirSync(dir, { recursive: true });
    }
    const serialized = JSON.stringify(root, null, JSON_INDENT) + '\n';
    const tmpPath = `${target.filePath}.ce-tmp-${process.pid}`;
    fs.writeFileSync(tmpPath, serialized, UTF8_ENCODING);
    fs.renameSync(tmpPath, target.filePath);
    return { target, status };
  } catch (err: any) {
    return { target, status: 'error', details: err?.message || String(err) };
  }
}

function normalizeServerKey(key: string): string {
  return key.toLowerCase().replace(/[^a-z0-9]/g, '');
}

function isCodeExplorerEntry(key: string, entry: Record<string, unknown>): boolean {
  if (normalizeServerKey(key) === MCP_SERVER_KEY) {
    return true;
  }
  const cmd = typeof entry.command === 'string' ? entry.command.trim() : '';
  if (cmd) {
    const base = path.basename(cmd.replace(/\\/g, '/')).toLowerCase().replace(/\.exe$/, '');
    const args = Array.isArray(entry.args) ? entry.args.map((a) => String(a).toLowerCase()) : [];
    if (base === 'ce' && args.includes(ARG_MCP)) {
      return true;
    }
  }
  return false;
}

function findCodeExplorerEntryKey(section: Record<string, any>): string | undefined {
  for (const [key, val] of Object.entries(section)) {
    if (val && typeof val === 'object' && !Array.isArray(val) && isCodeExplorerEntry(key, val)) {
      return key;
    }
  }
  return undefined;
}

function isMcpEntryReachableOrRemote(
  entry: Record<string, unknown>,
  platform: NodeJS.Platform,
  envPath: string | undefined
): boolean {
  if (
    (typeof entry.url === 'string' && entry.url.trim().length > 0) ||
    (typeof entry.serverUrl === 'string' && entry.serverUrl.trim().length > 0)
  ) {
    return true;
  }
  const cmd = typeof entry.command === 'string' ? entry.command : undefined;
  return isCommandReachable(cmd, platform, envPath);
}

export function isMcpAlreadyConfigured(
  filePath: string,
  sectionKey: string,
  platform: NodeJS.Platform = process.platform,
  envPath: string | undefined = process.env.PATH
): boolean {
  if (!fs.existsSync(filePath)) return false;
  try {
    const raw = fs.readFileSync(filePath, UTF8_ENCODING);
    if (!raw.trim()) return false;
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return false;

    const altSectionKey = sectionKey === SECTION_VSCODE_SERVERS ? SECTION_MCP_SERVERS : SECTION_VSCODE_SERVERS;
    for (const secName of [sectionKey, altSectionKey]) {
      const section = parsed[secName];
      if (!section || typeof section !== 'object' || Array.isArray(section)) continue;
      for (const [key, val] of Object.entries(section)) {
        if (
          val &&
          typeof val === 'object' &&
          !Array.isArray(val) &&
          isCodeExplorerEntry(key, val as Record<string, unknown>) &&
          isMcpEntryReachableOrRemote(val as Record<string, unknown>, platform, envPath)
        ) {
          return true;
        }
      }
    }
    return false;
  } catch (err) {
    return err ? false : false;
  }
}

export function isHostIdeMcpConfigured(options: {
  hostKind: HostIdeKind;
  workspaceRoot?: string;
  homeDir?: string;
  platform?: NodeJS.Platform;
  appDataDir?: string;
  xdgConfigHome?: string;
  envPath?: string;
}): boolean {
  const ctx: McpPathContext = {
    homeDir: options.homeDir || os.homedir(),
    platform: options.platform || process.platform,
    appDataDir: options.appDataDir ?? process.env.APPDATA,
    xdgConfigHome: options.xdgConfigHome ?? process.env.XDG_CONFIG_HOME,
    workspaceRoot: options.workspaceRoot,
  };
  const spec = getMcpEnvironmentSpec(options.hostKind);
  const checks: McpConfigCheckPath[] = spec ? [...spec.resolveCheckPaths(ctx)] : [];

  if (ctx.workspaceRoot) {
    checks.push({ filePath: path.join(ctx.workspaceRoot, '.mcp.json'), sectionKey: SECTION_MCP_SERVERS });
  }

  return checks.some((c) => isMcpAlreadyConfigured(c.filePath, c.sectionKey, ctx.platform, options.envPath));
}

export function shouldPromptForMcpRegistration(options: {
  promptSettingEnabled: boolean;
  consent: McpConsentState;
  hostAlreadyConfigured: boolean;
  canAutoRegister?: boolean;
}): boolean {
  return (
    options.promptSettingEnabled &&
    options.consent === undefined &&
    !options.hostAlreadyConfigured &&
    (options.canAutoRegister ?? true)
  );
}

export function registerNativeVsCodeMcpProvider(
  processManager: Pick<ProcessManager, 'resolveInstalledExecutableSync' | 'resolveExecutable'>,
  getWorkspaceRoot: () => string | undefined,
  extensionVersion: string,
  outputChannel: Pick<vscodeTypes.OutputChannel, 'appendLine'>,
  vscodeApi: any = getVsCode(),
  isEnabled: () => boolean = () => true
): { supported: boolean; notifyChanged: () => void; disposable?: vscodeTypes.Disposable } {
  const registerFn = vscodeApi?.lm?.registerMcpServerDefinitionProvider;
  const StdioDef = vscodeApi?.McpStdioServerDefinition;
  if (typeof registerFn !== 'function' || typeof StdioDef !== 'function') {
    return { supported: false, notifyChanged: () => {} };
  }

  const emitter = new vscodeApi.EventEmitter();
  const buildDefinition = (spec: McpExecutableSpec, wsRoot?: string) => {
    const args = [...spec.args, ARG_MCP, ARG_QUIET];
    const env: Record<string, string> = wsRoot ? { [ENV_WORKSPACE_ROOT]: wsRoot } : {};
    const def = new StdioDef(MCP_SERVER_LABEL, spec.command, args, env, extensionVersion);
    if (wsRoot && vscodeApi.Uri?.file) {
      def.cwd = vscodeApi.Uri.file(wsRoot);
    }
    return def;
  };

  const provider = {
    onDidChangeMcpServerDefinitions: emitter.event,
    provideMcpServerDefinitions: async () => {
      if (!isEnabled()) {
        return [];
      }
      const wsRoot = getWorkspaceRoot();
      const installed = processManager.resolveInstalledExecutableSync(wsRoot) || {
        command: 'ce',
        args: [],
      };
      return [buildDefinition(installed, wsRoot)];
    },
    resolveMcpServerDefinition: async (server: any) => {
      const wsRoot = getWorkspaceRoot();
      const resolved = await processManager.resolveExecutable(wsRoot);
      if (resolved) {
        server.command = resolved.command;
        server.args = [...resolved.args, ARG_MCP, ARG_QUIET];
        if (wsRoot) {
          server.env = { ...(server.env || {}), [ENV_WORKSPACE_ROOT]: wsRoot };
          if (vscodeApi.Uri?.file) {
            server.cwd = vscodeApi.Uri.file(wsRoot);
          }
        }
      }
      return server;
    },
  };

  const registration = vscodeApi.lm.registerMcpServerDefinitionProvider(MCP_PROVIDER_ID, provider);
  outputChannel.appendLine(`[MCP] Registered native VS Code MCP provider '${MCP_PROVIDER_ID}'.`);

  return {
    supported: true,
    notifyChanged: () => emitter.fire(undefined),
    disposable: {
      dispose: () => {
        registration.dispose();
        emitter.dispose();
      },
    },
  };
}

export async function applyMcpTargetsRegistration(options: {
  processManager: ProcessManager;
  getWorkspaceRoot: () => string | undefined;
  outputChannel: vscodeTypes.OutputChannel;
  targets: McpConfigTarget[];
  notifyNativeProviderChanged: () => void;
  force: boolean;
}): Promise<McpMergeOutcome[]> {
  const wsRoot = options.getWorkspaceRoot();
  const resolved = await options.processManager.resolveExecutable(wsRoot);
  if (!resolved) {
    options.outputChannel.appendLine('[MCP] Could not resolve CodeExplorer executable for MCP registration.');
    return [];
  }

  options.notifyNativeProviderChanged();

  const outcomes: McpMergeOutcome[] = [];
  for (const target of options.targets) {
    const outcome = mergeMcpServerConfigFile(target, resolved, { force: options.force });
    outcomes.push(outcome);
    if (outcome.status === 'added' || outcome.status === 'updated' || outcome.status === 'healed') {
      options.outputChannel.appendLine(
        `[MCP] ${outcome.status.toUpperCase()} '${MCP_SERVER_KEY}' in ${target.displayName} (${target.filePath}) -> ${resolved.command}`
      );
    } else if (outcome.status === 'skipped-invalid-json' || outcome.status === 'error') {
      options.outputChannel.appendLine(
        `[MCP] Skipped ${target.displayName} (${target.filePath}): ${outcome.details || outcome.status}`
      );
    }
  }
  return outcomes;
}

interface TargetQuickPickItem extends vscodeTypes.QuickPickItem {
  targetId: string;
  target?: McpConfigTarget;
}

function buildInteractiveQuickPickItems(
  hostKind: HostIdeKind,
  nativeSupported: boolean
): TargetQuickPickItem[] {
  const allTargets = resolveMcpTargets({
    hostKind,
    nativeProviderSupported: nativeSupported,
    includeAllKnownTargets: true,
  });

  const items: TargetQuickPickItem[] = [];
  if (nativeSupported) {
    items.push({
      label: NATIVE_VSCODE_DISPLAY_NAME,
      detail: NATIVE_VSCODE_DETAIL,
      picked: true,
      targetId: NATIVE_VSCODE_ID,
    });
  }
  for (const target of allTargets) {
    const isCurrentHost = target.id === hostKind;
    const alreadySet = isMcpAlreadyConfigured(target.filePath, target.sectionKey);
    items.push({
      label: target.displayName,
      detail: target.filePath,
      picked: (isCurrentHost && !nativeSupported) || alreadySet,
      targetId: target.id,
      target,
    });
  }
  return items;
}

async function runInteractiveMcpRegistration(
  vscode: typeof vscodeTypes,
  context: vscodeTypes.ExtensionContext,
  processManager: ProcessManager,
  getWorkspaceRoot: () => string | undefined,
  outputChannel: vscodeTypes.OutputChannel,
  nativeProvider: { supported: boolean; notifyChanged: () => void }
): Promise<void> {
  const hostKind = detectHostIdeKind(vscode.env?.appName, vscode.env?.uriScheme);
  const items = buildInteractiveQuickPickItems(hostKind, nativeProvider.supported);
  const selected = await vscode.window.showQuickPick(items, {
    canPickMany: true,
    placeHolder: QUICK_PICK_PLACEHOLDER,
  });
  if (!selected || selected.length === 0) {
    return;
  }

  const choseNative = selected.some((s) => s.targetId === NATIVE_VSCODE_ID);
  const chosenFileTargets = selected
    .filter((s): s is TargetQuickPickItem & { target: McpConfigTarget } => Boolean(s.target))
    .map((s) => ({ ...s.target, createIfMissing: true }));

  await context.globalState.update(STATE_MCP_CONSENT, CONSENT_APPROVED);
  const outcomes = await applyMcpTargetsRegistration({
    processManager,
    getWorkspaceRoot,
    outputChannel,
    targets: chosenFileTargets,
    notifyNativeProviderChanged: nativeProvider.notifyChanged,
    force: true,
  });

  const registeredNames = outcomes
    .filter((o) => o.status === 'added' || o.status === 'updated' || o.status === 'healed' || o.status === 'unchanged')
    .map((o) => o.target.displayName);
  if (choseNative) {
    registeredNames.unshift(NATIVE_VSCODE_DISPLAY_NAME);
  }
  if (registeredNames.length > 0) {
    vscode.window.showInformationMessage(`CodeExplorer MCP server registered for: ${registeredNames.join(', ')}.`);
  }
}

function promptUserForMcpConsent(
  vscode: typeof vscodeTypes,
  context: vscodeTypes.ExtensionContext,
  processManager: ProcessManager,
  getWorkspaceRoot: () => string | undefined,
  outputChannel: vscodeTypes.OutputChannel,
  hostPrimaryTargets: McpConfigTarget[],
  nativeProvider: { supported: boolean; notifyChanged: () => void }
): void {
  void vscode.window
    .showInformationMessage(PROMPT_REGISTER_MCP, ACTION_REGISTER_MCP, ACTION_LATER, ACTION_DONT_ASK_AGAIN)
    .then(async (choice) => {
      if (choice === ACTION_REGISTER_MCP) {
        await context.globalState.update(STATE_MCP_CONSENT, CONSENT_APPROVED);
        const outcomes = await applyMcpTargetsRegistration({
          processManager,
          getWorkspaceRoot,
          outputChannel,
          targets: hostPrimaryTargets,
          notifyNativeProviderChanged: nativeProvider.notifyChanged,
          force: false,
        });
        const names = outcomes
          .filter((o) => o.status === 'added' || o.status === 'updated' || o.status === 'healed' || o.status === 'unchanged')
          .map((o) => o.target.displayName);
        if (nativeProvider.supported && !names.includes(NATIVE_VSCODE_DISPLAY_NAME)) {
          names.unshift(NATIVE_VSCODE_DISPLAY_NAME);
        }
        vscode.window.showInformationMessage(
          `CodeExplorer MCP server registered for: ${names.join(', ') || 'current IDE'}.`
        );
      } else if (choice === ACTION_DONT_ASK_AGAIN) {
        await context.globalState.update(STATE_MCP_CONSENT, CONSENT_DISMISSED);
      }
    });
}

export function initializeMcpAutoRegistration(
  context: vscodeTypes.ExtensionContext,
  processManager: ProcessManager,
  getWorkspaceRoot: () => string | undefined,
  outputChannel: vscodeTypes.OutputChannel
): void {
  const vscode = getVsCode();
  if (!vscode) return;

  const getConsent = () => context.globalState.get<McpConsentState>(STATE_MCP_CONSENT);
  const extensionVersion = context.extension?.packageJSON?.version || '1.0.0';
  const nativeProvider = registerNativeVsCodeMcpProvider(
    processManager,
    getWorkspaceRoot,
    extensionVersion,
    outputChannel,
    vscode,
    () => getConsent() === CONSENT_APPROVED
  );
  if (nativeProvider.disposable) {
    context.subscriptions.push(nativeProvider.disposable);
  }

  const registerCmd = vscode.commands.registerCommand(CMD_REGISTER_MCP, async () => {
    try {
      await runInteractiveMcpRegistration(
        vscode,
        context,
        processManager,
        getWorkspaceRoot,
        outputChannel,
        nativeProvider
      );
    } catch (err: any) {
      outputChannel.appendLine(`[MCP] Manual registration failed: ${err?.message || err}`);
      vscode.window.showErrorMessage(`CodeExplorer MCP registration failed: ${err?.message || err}`);
    }
  });
  context.subscriptions.push(registerCmd);

  const hostKind = detectHostIdeKind(vscode.env?.appName, vscode.env?.uriScheme);
  const hostPrimaryTargets = resolveMcpTargets({
    hostKind,
    nativeProviderSupported: nativeProvider.supported,
    includeAllKnownTargets: false,
  }).filter((t) => t.createIfMissing);

  const consent = getConsent();
  if (consent === CONSENT_APPROVED) {
    void applyMcpTargetsRegistration({
      processManager,
      getWorkspaceRoot,
      outputChannel,
      targets: hostPrimaryTargets,
      notifyNativeProviderChanged: nativeProvider.notifyChanged,
      force: false,
    }).catch((err: any) => {
      outputChannel.appendLine(`[MCP] Self-healing check notice: ${err?.message || err}`);
    });
    return;
  }

  const promptEnabled = vscode.workspace
    .getConfiguration(CONFIG_NAMESPACE)
    .get<boolean>(SETTING_MCP_PROMPT_TO_REGISTER, true);
  const hostAlreadyConfigured = isHostIdeMcpConfigured({
    hostKind,
    workspaceRoot: getWorkspaceRoot(),
  });

  const canAutoRegister = nativeProvider.supported || hostPrimaryTargets.length > 0;
  if (
    shouldPromptForMcpRegistration({
      promptSettingEnabled: promptEnabled,
      consent,
      hostAlreadyConfigured,
      canAutoRegister,
    })
  ) {
    promptUserForMcpConsent(
      vscode,
      context,
      processManager,
      getWorkspaceRoot,
      outputChannel,
      hostPrimaryTargets,
      nativeProvider
    );
  }
}
