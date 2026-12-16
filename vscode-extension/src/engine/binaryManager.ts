import type * as vscodeTypes from 'vscode';
import * as path from 'path';
import * as fs from 'fs';
import { InstalledEngineCandidate } from './types';
import { ensureExecutablePermissions, getExecutableName } from './platform';
import { clearEngineDiscoveryCache } from './discovery';
import { getBestInstalledEngine, getBestInstalledEngineAsync } from './selector';

const MOD_VSCODE = 'vscode';
const CONFIG_SECTION = 'codeExplorer';
const SETTING_EXECUTABLE_PATH = 'executablePath';
const BIN_SUBDIR = 'bin';
const BIN_CE = 'ce';

function getVsCode(): typeof vscodeTypes | undefined {
  try {
    return require(MOD_VSCODE);
  } catch {
    return undefined;
  }
}

/**
 * Resolves the bundled platform-specific CodeExplorer native binary shipped inside the VSIX
 * (`<extensionPath>/bin/ce[.exe]`), with optional explicit override via `codeExplorer.executablePath`.
 */
export class BinaryManager {
  private context?: vscodeTypes.ExtensionContext;
  private outputChannel: vscodeTypes.OutputChannel;
  private cachedBestEngine: {
    workspaceRoot?: string;
    candidate: InstalledEngineCandidate | null;
    timestamp: number;
  } | null = null;
  private inFlightResolution: Promise<{ command: string; args: string[] } | null> | null = null;
  private static readonly ENGINE_CACHE_TTL_MS = 30000;

  constructor(outputChannel: vscodeTypes.OutputChannel, context?: vscodeTypes.ExtensionContext) {
    this.context = context;
    this.outputChannel = outputChannel;
  }

  setContext(context: vscodeTypes.ExtensionContext): void {
    this.context = context;
  }

  getExtensionRoot(): string {
    if (this.context?.extensionPath) {
      return this.context.extensionPath;
    }
    return path.resolve(__dirname, '..');
  }

  getExtensionVersion(): string {
    if (this.context?.extension?.packageJSON?.version) {
      return this.context.extension.packageJSON.version;
    }
    try {
      const extRoot = this.getExtensionRoot();
      const pkgPath = path.join(extRoot, 'package.json');
      if (fs.existsSync(pkgPath)) {
        const pkg = JSON.parse(fs.readFileSync(pkgPath, 'utf8'));
        if (pkg.version) return pkg.version;
      }
      const fallbackPkg = path.resolve(__dirname, '../../package.json');
      if (fs.existsSync(fallbackPkg)) {
        const pkg = JSON.parse(fs.readFileSync(fallbackPkg, 'utf8'));
        if (pkg.version) return pkg.version;
      }
    } catch {
      // Ignore
    }
    return '2.0.0';
  }

  getBundledBinaryPath(): string {
    const binName = getExecutableName(BIN_CE);
    return path.join(this.getExtensionRoot(), BIN_SUBDIR, binName);
  }

  invalidateEngineCache(): void {
    this.cachedBestEngine = null;
    clearEngineDiscoveryCache();
  }

  private getCustomExecutableSetting(): string {
    const vscode = getVsCode();
    const config = vscode?.workspace?.getConfiguration(CONFIG_SECTION);
    return config?.get<string>(SETTING_EXECUTABLE_PATH, '')?.trim() || process.env.CE_EXECUTABLE?.trim() || '';
  }

  getBestInstalledEngine(workspaceRoot?: string): InstalledEngineCandidate | null {
    const now = Date.now();
    if (
      this.cachedBestEngine &&
      this.cachedBestEngine.workspaceRoot === workspaceRoot &&
      now - this.cachedBestEngine.timestamp < BinaryManager.ENGINE_CACHE_TTL_MS
    ) {
      return this.cachedBestEngine.candidate;
    }

    const candidate = getBestInstalledEngine({
      workspaceRoot,
      extensionRoot: this.getExtensionRoot(),
      customExecutablePath: this.getCustomExecutableSetting(),
    });

    this.cachedBestEngine = { workspaceRoot, candidate, timestamp: now };
    return candidate;
  }

  async getBestInstalledEngineAsync(workspaceRoot?: string): Promise<InstalledEngineCandidate | null> {
    const now = Date.now();
    if (
      this.cachedBestEngine &&
      this.cachedBestEngine.workspaceRoot === workspaceRoot &&
      now - this.cachedBestEngine.timestamp < BinaryManager.ENGINE_CACHE_TTL_MS &&
      this.cachedBestEngine.candidate
    ) {
      return this.cachedBestEngine.candidate;
    }

    const candidate = await getBestInstalledEngineAsync({
      workspaceRoot,
      extensionRoot: this.getExtensionRoot(),
      customExecutablePath: this.getCustomExecutableSetting(),
    });

    this.cachedBestEngine = { workspaceRoot, candidate, timestamp: Date.now() };
    return candidate;
  }

  /**
   * Coalesced async resolution of the bundled (or explicitly configured custom) native executable.
   */
  async resolveEngine(workspaceRoot?: string): Promise<{ command: string; args: string[] } | null> {
    if (this.inFlightResolution) {
      return this.inFlightResolution;
    }

    const promise = this.resolveEngineCore(workspaceRoot);
    this.inFlightResolution = promise;
    try {
      return await promise;
    } finally {
      if (this.inFlightResolution === promise) {
        this.inFlightResolution = null;
      }
    }
  }

  private async resolveEngineCore(workspaceRoot?: string): Promise<{ command: string; args: string[] } | null> {
    const best = await this.getBestInstalledEngineAsync(workspaceRoot);
    if (best) {
      ensureExecutablePermissions(best.command);
      this.outputChannel.appendLine(
        `[BinaryManager] Resolved native CodeExplorer engine (${best.source}, v${best.version}): ${best.command}`
      );
      return { command: best.command, args: best.args };
    }

    const bundled = this.getBundledBinaryPath();
    if (fs.existsSync(bundled)) {
      ensureExecutablePermissions(bundled);
      this.outputChannel.appendLine(`[BinaryManager] Using bundled binary: ${bundled}`);
      return { command: bundled, args: [] };
    }

    return null;
  }
}
